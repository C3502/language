use crate::annotations::ConstantStrings;
use crate::annotations::{AnnotationSemantics, BuiltinMacro};
use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::resolve::type_key;
use crate::span::Span;
use crate::static_module_path::ModuleExpressionStrings;
use std::collections::{HashMap, HashSet};

pub(crate) struct SourceValidation {
    pub(crate) annotation_metadata: crate::annotations::metadata::ModuleAnnotations,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) module_expression_strings: ModuleExpressionStrings,
}

pub(crate) fn validate(source_file: &SourceFile) -> Vec<Diagnostic> {
    // An annotation declaration can depend on compile-time helpers even in an unapplied default.
    if !crate::annotations::default_expression_spans(&source_file.statements).is_empty() {
        let main = std::path::PathBuf::from("source.tsp");
        let files = [(main.clone(), source_file.clone())];
        return crate::compile_time::with_program(
            &files,
            &main,
            Default::default(),
            |context, _| {
                let semantics = AnnotationSemantics::from_source(source_file, None);
                Ok(
                    validate_with_semantics_and_compile_time(
                        source_file,
                        &semantics,
                        Some(context),
                    )
                    .diagnostics,
                )
            },
        )
        .unwrap_or_else(|diagnostics| diagnostics);
    }
    let annotation_validation = crate::annotations::validate(source_file);
    validate_with_annotation_validation(source_file, annotation_validation, None).diagnostics
}

pub(crate) fn validate_with_semantics_and_compile_time(
    source_file: &SourceFile,
    semantics: &AnnotationSemantics,
    compile_time: Option<crate::compile_time::Context<'_>>,
) -> SourceValidation {
    let annotation_validation = crate::annotations::validate_with_semantics_and_compile_time(
        source_file,
        semantics,
        compile_time.clone(),
    );
    validate_with_annotation_validation(source_file, annotation_validation, compile_time)
}

fn validate_with_annotation_validation(
    source_file: &SourceFile,
    annotation_validation: crate::annotations::AnnotationValidation,
    compile_time: Option<crate::compile_time::Context<'_>>,
) -> SourceValidation {
    let semantics = &annotation_validation.semantics;
    let mut match_enums = HashMap::new();
    collect_match_enums(&source_file.statements, "", &mut match_enums);
    let mut project_type_alias_diagnostics = Vec::new();
    if let Some(compile_time) = compile_time.as_ref() {
        validate_project_type_alias_cycles(compile_time, &mut project_type_alias_diagnostics);
    }
    let mut validator = Validator {
        static_paths: ConstantStrings::new(&source_file.statements, semantics, compile_time),
        semantics: semantics.clone(),
        match_subject_scopes: vec![HashMap::new()],
        match_enums,
        ..Validator::default()
    };
    validator.statements(&source_file.statements, YieldContext::default(), false);
    validator.default_export_limit(&source_file.statements);
    let mut declare_global_diagnostics = Vec::new();
    validate_statement_placement(
        &source_file.statements,
        StatementScope::Module,
        &mut declare_global_diagnostics,
    );
    validate_heritage_declarations(
        &source_file.statements,
        semantics,
        &mut declare_global_diagnostics,
    );
    validate_type_alias_cycles(&source_file.statements, &mut declare_global_diagnostics);
    declare_global_diagnostics.extend(project_type_alias_diagnostics);
    deduplicate_cyclic_alias_diagnostics(&mut declare_global_diagnostics);
    validate_member_conflicts(
        &source_file.statements,
        semantics,
        &mut declare_global_diagnostics,
    );
    let mut diagnostics = validator.diagnostics;
    diagnostics.extend(annotation_validation.diagnostics);
    diagnostics.extend(declare_global_diagnostics);
    SourceValidation {
        annotation_metadata: annotation_validation.metadata,
        diagnostics,
        module_expression_strings: validator.module_expression_strings,
    }
}

pub(crate) fn validate_statement_fragment(statement: &Statement) -> Vec<Diagnostic> {
    let mut validator = Validator {
        match_subject_scopes: vec![HashMap::new()],
        ..Validator::default()
    };
    validator.statement(statement, fragment_yield_context(), false);
    let mut diagnostics = validator.diagnostics;
    let statements = std::slice::from_ref(statement);
    validate_statement_placement(statements, StatementScope::Module, &mut diagnostics);
    validate_heritage_declarations(
        statements,
        &AnnotationSemantics::default(),
        &mut diagnostics,
    );
    validate_type_alias_cycles(statements, &mut diagnostics);
    validate_member_conflicts(
        statements,
        &AnnotationSemantics::default(),
        &mut diagnostics,
    );
    diagnostics
}

pub(crate) fn validate_expression_fragment(expression: &Expression) -> Vec<Diagnostic> {
    let mut validator = Validator {
        match_subject_scopes: vec![HashMap::new()],
        ..Validator::default()
    };
    validator.expression(expression, fragment_yield_context(), false);
    validator.diagnostics
}

pub(crate) fn validate_pattern_fragment(pattern: &Pattern) -> Vec<Diagnostic> {
    let mut validator = Validator::default();
    validator.pattern(pattern);
    validator.diagnostics
}

pub(crate) fn validate_annotation_fragment(annotation: &Annotation) -> Vec<Diagnostic> {
    let mut validator = Validator {
        match_subject_scopes: vec![HashMap::new()],
        ..Validator::default()
    };
    for argument in &annotation.arguments {
        match argument {
            AnnotationArgument::Expression(expression) => {
                validator.expression(expression, YieldContext::default(), false)
            }
            AnnotationArgument::Type(type_node) => validator.type_node(type_node),
            AnnotationArgument::Spread(spread) => {
                validator.expression(&spread.argument, YieldContext::default(), false)
            }
        }
    }
    validator.diagnostics
}

pub(crate) fn validate_parameter_fragment(parameter: &Parameter) -> Vec<Diagnostic> {
    let mut validator = Validator {
        match_subject_scopes: vec![HashMap::new()],
        ..Validator::default()
    };
    validator.parameters(
        std::slice::from_ref(parameter),
        YieldContext::default(),
        false,
    );
    validator.diagnostics
}

fn fragment_yield_context() -> YieldContext {
    YieldContext {
        generator: true,
        match_target: false,
        generator_finally: false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClassMemberShape {
    Field,
    Method,
    Getter,
    Setter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParameterShape<T = String> {
    optional: bool,
    is_rest: bool,
    type_key: Option<T>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TypeParameterShape<T = String> {
    constraint: Option<T>,
    default: Option<T>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SignatureShape<T = String> {
    type_parameters: Vec<TypeParameterShape<T>>,
    parameters: Vec<ParameterShape<T>>,
    return_type: Option<T>,
}

fn access_key(access: Option<AccessModifier>) -> u8 {
    match access {
        Some(AccessModifier::Private) => 2,
        Some(AccessModifier::Protected) => 1,
        Some(AccessModifier::Public) | None => 0,
    }
}

fn validate_member_conflicts(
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
                        | InterfaceMemberKind::ConstructSignature(_)
                        | InterfaceMemberKind::Return(_)
                        | InterfaceMemberKind::TypeAlias(_) => continue,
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
                let transparent =
                    has_transparent_annotation(&enum_declaration.annotations, semantics);
                if !enum_declaration.category(transparent).has_value() {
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

fn validate_class_member_conflicts(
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

fn member_name_key(name: &MemberName) -> Option<String> {
    match name {
        MemberName::Identifier(identifier) => Some(identifier.name.clone()),
        MemberName::String(string) => Some(string.value.clone()),
        MemberName::Number { text, .. } => Some(text.clone()),
        MemberName::Computed(_) => None,
    }
}

fn validate_function_overloads(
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

fn has_conditional_implementation_annotation(
    function: &FunctionDeclaration,
    semantics: &AnnotationSemantics,
) -> bool {
    has_conditional_implementation_annotations(&function.annotations, semantics)
}

fn has_conditional_implementation_annotations(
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
fn needs_parameter_type_inference(parameters: &[Parameter]) -> bool {
    parameters
        .iter()
        .any(|parameter| parameter.type_node.is_none() && parameter.default_value.is_some())
}

fn signature_shape(type_parameters: &[TypeParameter], parameters: &[Parameter]) -> SignatureShape {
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

fn parameter_signature<T>(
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

fn signature_type_parameter_mapping(type_parameter_names: &[String]) -> HashMap<String, String> {
    type_parameter_names
        .iter()
        .enumerate()
        .map(|(index, name)| (name.clone(), format!("__tsp_signature_{index}")))
        .collect()
}

fn signature_type_key(
    type_node: &TypeNode,
    mapping: &HashMap<String, String>,
    binder_counter: &mut usize,
) -> String {
    let mut normalized = type_node.clone();
    alpha_normalize_signature_type_node(&mut normalized, mapping, binder_counter);
    type_key(&normalized)
}

fn signature_bind_type_parameters(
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

fn alpha_normalize_signature_type_function(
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

fn alpha_normalize_signature_type_node(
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
        TypeNodeKind::Tuple(elements) => {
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

#[derive(Debug, Clone, PartialEq, Eq)]
enum MatchTypeCoverage {
    Number,
    String,
    Boolean,
    BigInt,
    Enum { name: String },
    EnumMember { owner: String, member: String },
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MatchEnumPayloadCoverage {
    Unspecified,
    Elements(Vec<MatchCoverage>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MatchArrayCoverage {
    prefix: Vec<MatchCoverage>,
    tail: MatchArrayTailCoverage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MatchArrayTailCoverage {
    Empty,
    Any,
    Elements(Box<MatchCoverage>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MatchRestCoverage {
    Any,
    Elements(MatchCoverage),
    Array(MatchArrayCoverage),
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MatchCoverage {
    Any,
    Or(Vec<MatchCoverage>),
    Literal(String),
    Type(MatchTypeCoverage),
    OrType(MatchTypeCoverage),
    Enum {
        owner: String,
        member: String,
        payload: MatchEnumPayloadCoverage,
    },
    Array(MatchArrayCoverage),
    Unknown,
}

fn pattern_coverage_alternatives(
    pattern: &Pattern,
    enums: &HashMap<String, MatchEnumDomain>,
) -> Vec<(Span, MatchCoverage)> {
    match &pattern.kind {
        PatternKind::Or(alternatives) => alternatives
            .iter()
            .flat_map(|alternative| {
                pattern_coverage_alternatives(alternative, enums)
                    .into_iter()
                    .map(|(span, coverage)| (span, or_alternative_coverage(coverage)))
                    .collect::<Vec<_>>()
            })
            .collect(),
        _ => vec![(pattern.span, pattern_coverage(pattern, enums))],
    }
}

fn or_alternative_coverage(coverage: MatchCoverage) -> MatchCoverage {
    match coverage {
        MatchCoverage::Type(type_coverage) => MatchCoverage::OrType(type_coverage),
        coverage => coverage,
    }
}

fn pattern_coverage(pattern: &Pattern, enums: &HashMap<String, MatchEnumDomain>) -> MatchCoverage {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Binding(_) => MatchCoverage::Any,
        PatternKind::Hole => MatchCoverage::Unknown,
        PatternKind::Literal(literal) => MatchCoverage::Literal(pattern_literal_key(literal)),
        PatternKind::SpecialConstant(identifier) => {
            MatchCoverage::Literal(format!("special:{}", identifier.name))
        }
        PatternKind::Type { type_node, .. } => runtime_type_pattern_coverage(type_node, enums),
        PatternKind::Or(alternatives) => MatchCoverage::Or(
            alternatives
                .iter()
                .map(|alternative| or_alternative_coverage(pattern_coverage(alternative, enums)))
                .collect(),
        ),
        PatternKind::Array(array) => array_pattern_coverage(array, enums),
        PatternKind::Enum {
            name,
            member,
            payload,
        } => {
            let payload = match payload {
                None => MatchEnumPayloadCoverage::Unspecified,
                Some(elements) if elements.is_empty() => MatchEnumPayloadCoverage::Unspecified,
                Some(elements) => MatchEnumPayloadCoverage::Elements(
                    elements
                        .iter()
                        .map(|element| pattern_coverage(element, enums))
                        .collect(),
                ),
            };
            MatchCoverage::Enum {
                owner: entity_name_key(name),
                member: member.name.clone(),
                payload,
            }
        }
        PatternKind::Rest(inner) => pattern_coverage(inner, enums),
    }
}

fn array_pattern_coverage(
    array: &ArrayPattern,
    enums: &HashMap<String, MatchEnumDomain>,
) -> MatchCoverage {
    let mut prefix = Vec::new();
    let mut tail = MatchArrayTailCoverage::Empty;
    for (index, element) in array.elements.iter().enumerate() {
        match &element.kind {
            PatternKind::Rest(inner) => {
                if index + 1 != array.elements.len()
                    || !matches!(tail, MatchArrayTailCoverage::Empty)
                {
                    return MatchCoverage::Unknown;
                }
                match rest_pattern_coverage(inner, enums) {
                    MatchRestCoverage::Any => tail = MatchArrayTailCoverage::Any,
                    MatchRestCoverage::Elements(coverage) => {
                        tail = array_tail_elements(coverage);
                    }
                    MatchRestCoverage::Array(coverage) => {
                        prefix.extend(coverage.prefix);
                        tail = coverage.tail;
                    }
                    MatchRestCoverage::Unknown => return MatchCoverage::Unknown,
                }
            }
            PatternKind::Hole => prefix.push(MatchCoverage::Any),
            _ => {
                let coverage = pattern_coverage(element, enums);
                if matches!(coverage, MatchCoverage::Unknown) {
                    return MatchCoverage::Unknown;
                }
                prefix.push(coverage);
            }
        }
    }
    MatchCoverage::Array(MatchArrayCoverage { prefix, tail })
}

fn array_tail_elements(coverage: MatchCoverage) -> MatchArrayTailCoverage {
    if matches!(coverage, MatchCoverage::Any) {
        MatchArrayTailCoverage::Any
    } else {
        MatchArrayTailCoverage::Elements(Box::new(coverage))
    }
}

fn rest_pattern_coverage(
    pattern: &Pattern,
    enums: &HashMap<String, MatchEnumDomain>,
) -> MatchRestCoverage {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Binding(_) | PatternKind::Hole => {
            MatchRestCoverage::Any
        }
        PatternKind::Or(alternatives) => {
            let mut coverages = Vec::with_capacity(alternatives.len());
            for alternative in alternatives {
                match rest_pattern_coverage(alternative, enums) {
                    MatchRestCoverage::Any => return MatchRestCoverage::Any,
                    MatchRestCoverage::Unknown => return MatchRestCoverage::Unknown,
                    coverage => coverages.push(coverage),
                }
            }
            if coverages.is_empty() {
                return MatchRestCoverage::Unknown;
            }
            let mut elements = Vec::with_capacity(coverages.len());
            let mut all_elements = true;
            for coverage in &coverages {
                if let MatchRestCoverage::Elements(element) = coverage {
                    elements.push(element.clone());
                } else {
                    all_elements = false;
                    break;
                }
            }
            if all_elements {
                MatchRestCoverage::Elements(MatchCoverage::Or(elements))
            } else if coverages.iter().all(|coverage| coverage == &coverages[0]) {
                coverages
                    .into_iter()
                    .next()
                    .unwrap_or(MatchRestCoverage::Unknown)
            } else {
                MatchRestCoverage::Unknown
            }
        }
        PatternKind::Type { type_node, .. } => rest_type_coverage(type_node, enums),
        PatternKind::Array(array) => match array_pattern_coverage(array, enums) {
            MatchCoverage::Array(coverage) => MatchRestCoverage::Array(coverage),
            _ => MatchRestCoverage::Unknown,
        },
        PatternKind::Literal(_) | PatternKind::SpecialConstant(_) | PatternKind::Enum { .. } => {
            match pattern_coverage(pattern, enums) {
                MatchCoverage::Unknown => MatchRestCoverage::Unknown,
                coverage => MatchRestCoverage::Elements(coverage),
            }
        }
        PatternKind::Rest(_) => MatchRestCoverage::Unknown,
    }
}

fn rest_type_coverage(
    type_node: &TypeNode,
    enums: &HashMap<String, MatchEnumDomain>,
) -> MatchRestCoverage {
    match &type_node.kind {
        TypeNodeKind::Wildcard => MatchRestCoverage::Any,
        TypeNodeKind::Parenthesized(inner) | TypeNodeKind::Readonly(inner) => {
            rest_type_coverage(inner, enums)
        }
        TypeNodeKind::Array(element) => rest_array_element_coverage(element, enums),
        TypeNodeKind::Tuple(elements) => tuple_type_array_coverage(elements, enums)
            .map(MatchRestCoverage::Array)
            .unwrap_or(MatchRestCoverage::Unknown),
        TypeNodeKind::Named { name, arguments }
            if arguments.len() == 1 && matches!(name.name.as_str(), "Array" | "ReadonlyArray") =>
        {
            rest_array_element_coverage(&arguments[0], enums)
        }
        TypeNodeKind::Qualified { name, arguments }
            if arguments.len() == 1
                && matches!(
                    entity_name_key(name).rsplit('.').next(),
                    Some("Array" | "ReadonlyArray")
                ) =>
        {
            rest_array_element_coverage(&arguments[0], enums)
        }
        _ => deterministic_rest_elements(runtime_type_pattern_coverage(type_node, enums)),
    }
}

fn rest_array_element_coverage(
    element: &TypeNode,
    enums: &HashMap<String, MatchEnumDomain>,
) -> MatchRestCoverage {
    deterministic_rest_elements(runtime_type_pattern_coverage(element, enums))
}

fn deterministic_rest_elements(coverage: MatchCoverage) -> MatchRestCoverage {
    match &coverage {
        MatchCoverage::Any => MatchRestCoverage::Any,
        MatchCoverage::Unknown
        | MatchCoverage::Or(_)
        | MatchCoverage::OrType(_)
        | MatchCoverage::Array(_)
        | MatchCoverage::Enum { .. }
        | MatchCoverage::Type(MatchTypeCoverage::Other(_)) => MatchRestCoverage::Unknown,
        MatchCoverage::Literal(_) | MatchCoverage::Type(_) => MatchRestCoverage::Elements(coverage),
    }
}

fn tuple_type_array_coverage(
    elements: &[TypeNode],
    enums: &HashMap<String, MatchEnumDomain>,
) -> Option<MatchArrayCoverage> {
    let mut prefix = Vec::new();
    let mut tail = MatchArrayTailCoverage::Empty;
    for (index, element) in elements.iter().enumerate() {
        match &element.kind {
            TypeNodeKind::Rest(inner) => {
                if index + 1 != elements.len() || !matches!(tail, MatchArrayTailCoverage::Empty) {
                    return None;
                }
                let inner = tuple_element_type(inner)?;
                match rest_type_coverage(inner, enums) {
                    MatchRestCoverage::Any => tail = MatchArrayTailCoverage::Any,
                    MatchRestCoverage::Elements(coverage) => {
                        tail = array_tail_elements(coverage);
                    }
                    MatchRestCoverage::Array(coverage) => {
                        prefix.extend(coverage.prefix);
                        tail = coverage.tail;
                    }
                    MatchRestCoverage::Unknown => return None,
                }
            }
            TypeNodeKind::NamedTupleElement {
                optional: false,
                type_node,
                ..
            } => {
                let coverage = runtime_type_pattern_coverage(type_node, enums);
                if matches!(coverage, MatchCoverage::Unknown) {
                    return None;
                }
                prefix.push(coverage);
            }
            TypeNodeKind::NamedTupleElement { optional: true, .. } | TypeNodeKind::Optional(_) => {
                return None
            }
            _ => {
                let coverage = runtime_type_pattern_coverage(element, enums);
                if matches!(coverage, MatchCoverage::Unknown) {
                    return None;
                }
                prefix.push(coverage);
            }
        }
    }
    Some(MatchArrayCoverage { prefix, tail })
}

fn tuple_element_type(type_node: &TypeNode) -> Option<&TypeNode> {
    match &type_node.kind {
        TypeNodeKind::NamedTupleElement {
            optional: false,
            type_node,
            ..
        } => Some(type_node),
        TypeNodeKind::NamedTupleElement { optional: true, .. } | TypeNodeKind::Optional(_) => None,
        _ => Some(type_node),
    }
}

fn runtime_type_pattern_coverage(
    type_node: &TypeNode,
    enums: &HashMap<String, MatchEnumDomain>,
) -> MatchCoverage {
    match &type_node.kind {
        TypeNodeKind::Wildcard => MatchCoverage::Any,
        TypeNodeKind::Infer { constraint, .. } => match constraint {
            None => MatchCoverage::Unknown,
            Some(constraint) => MatchCoverage::Type(MatchTypeCoverage::Other(format!(
                "infer({})",
                type_key(constraint)
            ))),
        },
        TypeNodeKind::Literal(literal) => MatchCoverage::Literal(type_literal_match_key(literal)),
        TypeNodeKind::Named { name, arguments } if arguments.is_empty() => {
            match name.name.as_str() {
                "Number" => MatchCoverage::Type(MatchTypeCoverage::Number),
                "String" => MatchCoverage::Type(MatchTypeCoverage::String),
                "Boolean" => MatchCoverage::Type(MatchTypeCoverage::Boolean),
                "BigInt" => MatchCoverage::Type(MatchTypeCoverage::BigInt),
                _ if enums.contains_key(&name.name) => {
                    MatchCoverage::Type(MatchTypeCoverage::Enum {
                        name: name.name.clone(),
                    })
                }
                _ => MatchCoverage::Type(MatchTypeCoverage::Other(format!("type:{}", name.name))),
            }
        }
        TypeNodeKind::Qualified { name, arguments } if arguments.is_empty() => {
            let path = entity_name_key(name);
            if enums.contains_key(&path) {
                MatchCoverage::Type(MatchTypeCoverage::Enum { name: path })
            } else if let Some((owner, member)) = path.rsplit_once('.') {
                if enums.contains_key(owner) {
                    MatchCoverage::Type(MatchTypeCoverage::EnumMember {
                        owner: owner.to_owned(),
                        member: member.to_owned(),
                    })
                } else {
                    MatchCoverage::Type(MatchTypeCoverage::Other(format!("type:{path}")))
                }
            } else {
                MatchCoverage::Type(MatchTypeCoverage::Other(format!("type:{path}")))
            }
        }
        TypeNodeKind::Parenthesized(inner) => runtime_type_pattern_coverage(inner, enums),
        _ => MatchCoverage::Type(MatchTypeCoverage::Other(format!(
            "type:{}",
            type_key(type_node)
        ))),
    }
}

fn type_literal_match_key(literal: &TypeLiteral) -> String {
    match literal {
        TypeLiteral::String(string) => format!("string:{}", string.value),
        TypeLiteral::Number(text) => format!("number:{}", canonical_number(text)),
        TypeLiteral::BigInt(text) => {
            format!("bigint:{}", crate::pattern_values::canonical_bigint(text))
        }
        TypeLiteral::Boolean(value) => format!("boolean:{value}"),
        TypeLiteral::Null => "null".to_owned(),
        TypeLiteral::Undefined => "undefined".to_owned(),
    }
}

fn collect_pattern_duplicate_keys(pattern: &Pattern, keys: &mut Vec<(String, Span)>) {
    match &pattern.kind {
        PatternKind::Wildcard
        | PatternKind::Hole
        | PatternKind::Binding(_)
        | PatternKind::Type { .. }
        | PatternKind::Array(_) => {}
        PatternKind::Literal(literal) => {
            keys.push((pattern_literal_key(literal), pattern.span));
        }
        PatternKind::SpecialConstant(identifier) => {
            keys.push((format!("special:{}", identifier.name), pattern.span));
        }
        PatternKind::Enum {
            name,
            member,
            payload,
        } => {
            let prefix = format!("enum:{}.{}", entity_name_key(name), member.name);
            if let Some(payload) = payload.as_ref().filter(|payload| !payload.is_empty()) {
                for signature in pattern_duplicate_payload_signatures(payload) {
                    keys.push((format!("{prefix}({signature})"), pattern.span));
                }
            } else {
                keys.push((prefix, pattern.span));
            }
        }
        PatternKind::Or(alternatives) => {
            for alternative in alternatives {
                collect_pattern_duplicate_keys(alternative, keys);
            }
        }
        PatternKind::Rest(inner) => collect_pattern_duplicate_keys(inner, keys),
    }
}

fn pattern_duplicate_payload_signatures(patterns: &[Pattern]) -> Vec<String> {
    let mut signatures = vec![Vec::new()];
    for pattern in patterns {
        let options = pattern_duplicate_payload_keys(pattern);
        let mut next = Vec::new();
        for signature in &signatures {
            for option in &options {
                let mut signature = signature.clone();
                signature.push(option.clone());
                next.push(signature);
            }
        }
        signatures = next;
    }
    signatures
        .into_iter()
        .map(|signature| signature.join(","))
        .collect()
}

fn pattern_duplicate_payload_keys(pattern: &Pattern) -> Vec<String> {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Hole | PatternKind::Binding(_) => {
            vec!["*".to_owned()]
        }
        PatternKind::Literal(literal) => vec![pattern_literal_key(literal)],
        PatternKind::SpecialConstant(identifier) => {
            vec![format!("special:{}", identifier.name)]
        }
        PatternKind::Enum {
            name,
            member,
            payload,
        } => {
            let prefix = format!("enum:{}.{}", entity_name_key(name), member.name);
            if let Some(payload) = payload.as_ref().filter(|payload| !payload.is_empty()) {
                pattern_duplicate_payload_signatures(payload)
                    .into_iter()
                    .map(|signature| format!("{prefix}({signature})"))
                    .collect()
            } else {
                vec![prefix]
            }
        }
        PatternKind::Or(alternatives) => alternatives
            .iter()
            .flat_map(pattern_duplicate_payload_keys)
            .collect(),
        PatternKind::Rest(inner) => pattern_duplicate_payload_keys(inner),
        PatternKind::Type { type_node, .. } => match &type_node.kind {
            TypeNodeKind::Wildcard => vec!["*".to_owned()],
            _ => vec![format!("type:{}", type_key(type_node))],
        },
        PatternKind::Array(_) => vec![format!("array:{}", pattern.span.start)],
    }
}

fn coverage_covered_by_previous(previous: &[MatchCoverage], later: &MatchCoverage) -> bool {
    match later {
        MatchCoverage::Or(alternatives) => {
            !alternatives.is_empty()
                && alternatives
                    .iter()
                    .all(|alternative| coverage_covered_by_previous(previous, alternative))
        }
        MatchCoverage::Unknown => false,
        _ => previous
            .iter()
            .any(|earlier| coverage_covers(earlier, later)),
    }
}

fn coverage_covers(earlier: &MatchCoverage, later: &MatchCoverage) -> bool {
    if matches!(earlier, MatchCoverage::Any) {
        return true;
    }
    if matches!(later, MatchCoverage::Unknown) {
        return false;
    }
    match (earlier, later) {
        (MatchCoverage::Or(alternatives), later) => alternatives
            .iter()
            .any(|alternative| coverage_covers(alternative, later)),
        (earlier, MatchCoverage::Or(alternatives)) => {
            !alternatives.is_empty()
                && alternatives
                    .iter()
                    .all(|alternative| coverage_covers(earlier, alternative))
        }
        (MatchCoverage::Literal(earlier), MatchCoverage::Literal(later)) => earlier == later,
        (
            MatchCoverage::Type(earlier) | MatchCoverage::OrType(earlier),
            MatchCoverage::Type(later) | MatchCoverage::OrType(later),
        ) => type_coverage_covers(earlier, later),
        (MatchCoverage::Type(earlier), MatchCoverage::Literal(later)) => {
            type_coverage_covers_literal(earlier, later)
        }
        (
            MatchCoverage::Enum {
                owner: earlier_owner,
                member: earlier_member,
                payload: earlier_payload,
            },
            MatchCoverage::Enum {
                owner: later_owner,
                member: later_member,
                payload: later_payload,
            },
        ) => {
            earlier_owner == later_owner
                && earlier_member == later_member
                && enum_payload_covers(earlier_payload, later_payload)
        }
        (
            MatchCoverage::Type(type_coverage),
            MatchCoverage::Enum {
                owner,
                member,
                payload: _,
            },
        ) => type_coverage_covers_enum(type_coverage, owner, member),
        (MatchCoverage::Array(earlier), MatchCoverage::Array(later)) => {
            array_coverage_covers(earlier, later)
        }
        _ => false,
    }
}

fn type_coverage_covers(earlier: &MatchTypeCoverage, later: &MatchTypeCoverage) -> bool {
    match (earlier, later) {
        (MatchTypeCoverage::Number, MatchTypeCoverage::Number)
        | (MatchTypeCoverage::String, MatchTypeCoverage::String)
        | (MatchTypeCoverage::Boolean, MatchTypeCoverage::Boolean)
        | (MatchTypeCoverage::BigInt, MatchTypeCoverage::BigInt) => true,
        (MatchTypeCoverage::Enum { name: earlier }, MatchTypeCoverage::Enum { name: later }) => {
            earlier == later
        }
        (MatchTypeCoverage::Enum { name }, MatchTypeCoverage::EnumMember { owner, .. }) => {
            name == owner
        }
        (
            MatchTypeCoverage::EnumMember {
                owner: earlier_owner,
                member: earlier_member,
            },
            MatchTypeCoverage::EnumMember {
                owner: later_owner,
                member: later_member,
            },
        ) => earlier_owner == later_owner && earlier_member == later_member,
        (MatchTypeCoverage::Other(earlier), MatchTypeCoverage::Other(later)) => earlier == later,
        _ => false,
    }
}

fn type_coverage_covers_literal(type_coverage: &MatchTypeCoverage, literal: &str) -> bool {
    match type_coverage {
        MatchTypeCoverage::Number => {
            literal.starts_with("number:")
                || matches!(
                    literal,
                    "special:NaN" | "special:Infinity" | "special:-Infinity"
                )
        }
        MatchTypeCoverage::String => literal.starts_with("string:"),
        MatchTypeCoverage::Boolean => literal.starts_with("boolean:"),
        MatchTypeCoverage::BigInt => literal.starts_with("bigint:"),
        MatchTypeCoverage::Enum { .. }
        | MatchTypeCoverage::EnumMember { .. }
        | MatchTypeCoverage::Other(_) => false,
    }
}

fn type_coverage_covers_enum(type_coverage: &MatchTypeCoverage, owner: &str, member: &str) -> bool {
    match type_coverage {
        MatchTypeCoverage::Enum { name } => name == owner,
        MatchTypeCoverage::EnumMember {
            owner: type_owner,
            member: type_member,
        } => type_owner == owner && type_member == member,
        _ => false,
    }
}

fn enum_payload_covers(
    earlier: &MatchEnumPayloadCoverage,
    later: &MatchEnumPayloadCoverage,
) -> bool {
    match (earlier, later) {
        (MatchEnumPayloadCoverage::Unspecified, _) => true,
        (MatchEnumPayloadCoverage::Elements(_), MatchEnumPayloadCoverage::Unspecified) => false,
        (
            MatchEnumPayloadCoverage::Elements(earlier),
            MatchEnumPayloadCoverage::Elements(later),
        ) => {
            earlier.len() == later.len()
                && earlier
                    .iter()
                    .zip(later)
                    .all(|(earlier, later)| coverage_covers(earlier, later))
        }
    }
}

fn array_coverage_covers(earlier: &MatchArrayCoverage, later: &MatchArrayCoverage) -> bool {
    let earlier_min = earlier.prefix.len();
    let later_min = later.prefix.len();
    match &earlier.tail {
        MatchArrayTailCoverage::Empty => {
            if !matches!(&later.tail, MatchArrayTailCoverage::Empty) || later_min != earlier_min {
                return false;
            }
        }
        MatchArrayTailCoverage::Any | MatchArrayTailCoverage::Elements(_) => {
            if later_min < earlier_min {
                return false;
            }
        }
    }

    for (index, earlier_element) in earlier.prefix.iter().enumerate() {
        if index < later.prefix.len() {
            if !coverage_covers(earlier_element, &later.prefix[index]) {
                return false;
            }
        } else {
            match &later.tail {
                MatchArrayTailCoverage::Any => {
                    if !coverage_covers(earlier_element, &MatchCoverage::Any) {
                        return false;
                    }
                }
                MatchArrayTailCoverage::Elements(later_element) => {
                    if !coverage_covers(earlier_element, later_element) {
                        return false;
                    }
                }
                MatchArrayTailCoverage::Empty => return false,
            }
        }
    }

    let MatchArrayTailCoverage::Elements(earlier_element) = &earlier.tail else {
        return true;
    };
    for later_element in later.prefix.iter().skip(earlier_min) {
        if !coverage_covers(earlier_element, later_element) {
            return false;
        }
    }
    match &later.tail {
        MatchArrayTailCoverage::Empty => true,
        MatchArrayTailCoverage::Any => coverage_covers(earlier_element, &MatchCoverage::Any),
        MatchArrayTailCoverage::Elements(later_element) => {
            coverage_covers(earlier_element, later_element)
        }
    }
}

fn pattern_literal_key(literal: &PatternLiteral) -> String {
    match literal {
        PatternLiteral::Number(text) => format!("number:{}", canonical_number(text)),
        PatternLiteral::BigInt(text) => {
            format!("bigint:{}", crate::pattern_values::canonical_bigint(text))
        }
        PatternLiteral::String(string) => format!("string:{}", string.value),
        PatternLiteral::Boolean(value) => format!("boolean:{value}"),
        PatternLiteral::Null => "null".to_owned(),
        PatternLiteral::Undefined => "undefined".to_owned(),
    }
}

fn collect_type_pattern_coverage(
    type_node: &TypeNode,
    keys: &mut Vec<(String, Span)>,
    catch_all: &mut bool,
) {
    match &type_node.kind {
        TypeNodeKind::Wildcard => *catch_all = true,
        TypeNodeKind::Infer {
            constraint: None, ..
        } => *catch_all = true,
        TypeNodeKind::Infer {
            constraint: Some(constraint),
            ..
        } => {
            keys.push((format!("infer:{}", type_key(constraint)), type_node.span));
        }
        TypeNodeKind::Literal(literal) => {
            keys.push((type_literal_key(literal), type_node.span));
        }
        TypeNodeKind::Named { name, arguments } if arguments.is_empty() => {
            keys.push((format!("type:{}", name.name), type_node.span));
        }
        TypeNodeKind::Qualified { name, arguments } if arguments.is_empty() => {
            keys.push((format!("type:{}", entity_name_key(name)), type_node.span));
        }
        TypeNodeKind::Parenthesized(inner) => {
            collect_type_pattern_coverage(inner, keys, catch_all);
        }
        _ => {}
    }
}

fn type_literal_key(literal: &TypeLiteral) -> String {
    match literal {
        TypeLiteral::String(string) => format!("type:string:{}", string.value),
        TypeLiteral::Number(text) => format!("type:number:{}", canonical_number(text)),
        TypeLiteral::BigInt(text) => format!(
            "type:bigint:{}",
            crate::pattern_values::canonical_bigint(text)
        ),
        TypeLiteral::Boolean(value) => format!("type:boolean:{value}"),
        TypeLiteral::Null => "type:null".to_owned(),
        TypeLiteral::Undefined => "type:undefined".to_owned(),
    }
}

fn canonical_number(text: &str) -> String {
    let normalized = text.replace('_', "");
    match normalized.parse::<f64>() {
        Ok(0.0) => 0f64.to_bits().to_string(),
        Ok(value) if value.is_finite() => value.to_bits().to_string(),
        _ => normalized,
    }
}

fn entity_name_key(name: &EntityName) -> String {
    name.segments
        .iter()
        .map(|segment| segment.name.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MatchEnumLiteralKinds {
    known: bool,
    number: bool,
    string: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MatchEnumDomain {
    name: String,
    literal_kinds: MatchEnumLiteralKinds,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MatchSubjectDomain {
    Number,
    String,
    Boolean,
    Enum(MatchEnumDomain),
}

impl MatchSubjectDomain {
    fn label(&self) -> &str {
        match self {
            Self::Number => "Number",
            Self::String => "String",
            Self::Boolean => "Boolean",
            Self::Enum(domain) => &domain.name,
        }
    }
}

fn collect_match_enums(
    statements: &[Statement],
    prefix: &str,
    enums: &mut HashMap<String, MatchEnumDomain>,
) {
    for statement in statements {
        collect_match_enums_from_statement(statement, prefix, enums);
    }
}

fn collect_match_enums_from_statement(
    statement: &Statement,
    prefix: &str,
    enums: &mut HashMap<String, MatchEnumDomain>,
) {
    let statement = match &statement.kind {
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(declaration) | ExportKind::DefaultDeclaration(declaration) => {
                declaration.as_ref()
            }
            _ => statement,
        },
        _ => statement,
    };

    match &statement.kind {
        StatementKind::Enum(enum_declaration) => {
            let name = if prefix.is_empty() {
                enum_declaration.name.name.clone()
            } else {
                format!("{prefix}.{}", enum_declaration.name.name)
            };
            enums.insert(name.clone(), match_enum_domain(name, enum_declaration));
        }
        StatementKind::Namespace(namespace) => {
            let namespace_name = entity_name_key(&namespace.name);
            let nested_prefix = if prefix.is_empty() {
                namespace_name
            } else {
                format!("{prefix}.{namespace_name}")
            };
            collect_match_enums(&namespace.body, &nested_prefix, enums);
        }
        StatementKind::DeclareGlobal(declare_global) => {
            collect_match_enums(&declare_global.body, prefix, enums);
        }
        _ => {}
    }
}

fn match_enum_domain(name: String, declaration: &EnumDeclaration) -> MatchEnumDomain {
    if declaration
        .members
        .iter()
        .any(|member| member.fields.is_some())
    {
        return MatchEnumDomain {
            name,
            literal_kinds: MatchEnumLiteralKinds {
                known: true,
                number: false,
                string: false,
            },
        };
    }

    if declaration
        .members
        .iter()
        .any(|member| member.member_type.is_some())
    {
        return MatchEnumDomain {
            name,
            literal_kinds: MatchEnumLiteralKinds {
                known: false,
                number: false,
                string: false,
            },
        };
    }

    let mut number = false;
    let mut string = false;
    for member in &declaration.members {
        match &member.initializer {
            None
            | Some(Expression {
                kind: ExpressionKind::NumberLiteral(_),
                ..
            }) => number = true,
            Some(Expression {
                kind: ExpressionKind::StringLiteral(_),
                ..
            }) => string = true,
            Some(_) => {
                return MatchEnumDomain {
                    name,
                    literal_kinds: MatchEnumLiteralKinds {
                        known: false,
                        number: false,
                        string: false,
                    },
                };
            }
        }
    }

    MatchEnumDomain {
        name,
        literal_kinds: MatchEnumLiteralKinds {
            known: true,
            number,
            string,
        },
    }
}

fn literal_intersects_domain(domain: &MatchSubjectDomain, literal: &PatternLiteral) -> bool {
    match domain {
        MatchSubjectDomain::Number => matches!(literal, PatternLiteral::Number(_)),
        MatchSubjectDomain::String => matches!(literal, PatternLiteral::String(_)),
        MatchSubjectDomain::Boolean => matches!(literal, PatternLiteral::Boolean(_)),
        MatchSubjectDomain::Enum(domain) if domain.literal_kinds.known => match literal {
            PatternLiteral::Number(_) => domain.literal_kinds.number,
            PatternLiteral::String(_) => domain.literal_kinds.string,
            PatternLiteral::BigInt(_)
            | PatternLiteral::Boolean(_)
            | PatternLiteral::Null
            | PatternLiteral::Undefined => false,
        },
        MatchSubjectDomain::Enum(_) => true,
    }
}

#[derive(Debug)]
struct HeritageDeclaration {
    name: String,
    kind: HeritageDeclarationKind,
    transparent: bool,
    extends: Vec<(String, Span)>,
    parents: Vec<(String, Span)>,
    type_parameters: HashSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeritageDeclarationKind {
    Class,
    Interface,
}

fn validate_type_alias_cycles(statements: &[Statement], diagnostics: &mut Vec<Diagnostic>) {
    fn direct_alias_target(type_node: &TypeNode) -> Option<&str> {
        match &type_node.kind {
            TypeNodeKind::Named { name, .. } => Some(name.name.as_str()),
            TypeNodeKind::Parenthesized(inner) => direct_alias_target(inner),
            _ => None,
        }
    }

    fn unwrapped_statement(statement: &Statement) -> &Statement {
        match &statement.kind {
            StatementKind::Export(ExportDeclaration {
                kind: ExportKind::Declaration(child) | ExportKind::DefaultDeclaration(child),
                ..
            }) => unwrapped_statement(child),
            _ => statement,
        }
    }

    fn visit_scope(statements: &[Statement], diagnostics: &mut Vec<Diagnostic>) {
        let mut aliases = HashMap::new();
        for statement in statements {
            let statement = unwrapped_statement(statement);
            if let StatementKind::TypeAlias(alias) = &statement.kind {
                aliases.entry(alias.name.name.as_str()).or_insert(alias);
            }
        }
        let edges = aliases
            .iter()
            .map(|(name, alias)| {
                let target = direct_alias_target(&alias.type_node).filter(|target| {
                    aliases.contains_key(target)
                        && !alias
                            .type_parameters
                            .iter()
                            .any(|parameter| parameter.name.name == *target)
                });
                (*name, target)
            })
            .collect::<HashMap<_, _>>();
        let mut states = HashMap::<&str, u8>::new();
        let mut stack = Vec::new();
        let mut reported = HashSet::new();

        fn visit<'a>(
            name: &'a str,
            aliases: &HashMap<&'a str, &'a TypeAliasDeclaration>,
            edges: &HashMap<&'a str, Option<&'a str>>,
            states: &mut HashMap<&'a str, u8>,
            stack: &mut Vec<&'a str>,
            reported: &mut HashSet<String>,
            diagnostics: &mut Vec<Diagnostic>,
        ) {
            states.insert(name, 1);
            stack.push(name);
            if let Some(Some(target)) = edges.get(name) {
                match states.get(target).copied().unwrap_or(0) {
                    0 => visit(target, aliases, edges, states, stack, reported, diagnostics),
                    1 => {
                        let cycle_start = stack
                            .iter()
                            .position(|candidate| *candidate == *target)
                            .unwrap_or(0);
                        let cycle = stack[cycle_start..]
                            .iter()
                            .copied()
                            .chain(std::iter::once(*target))
                            .collect::<Vec<_>>();
                        for name in &cycle[..cycle.len() - 1] {
                            if !reported.insert((*name).to_owned()) {
                                continue;
                            }
                            let Some(alias) = aliases.get(name) else {
                                continue;
                            };
                            diagnostics.push(Diagnostic::error_with_code(
                                alias.name.span,
                                "cyclic-type-alias",
                                format!("type alias cycle: {}", cycle.join(" -> ")),
                            ));
                        }
                    }
                    _ => {}
                }
            }
            stack.pop();
            states.insert(name, 2);
        }

        for name in aliases.keys() {
            if states.get(name).copied().unwrap_or(0) == 0 {
                visit(
                    name,
                    &aliases,
                    &edges,
                    &mut states,
                    &mut stack,
                    &mut reported,
                    diagnostics,
                );
            }
        }

        for statement in statements {
            match &unwrapped_statement(statement).kind {
                StatementKind::Namespace(namespace) => visit_scope(&namespace.body, diagnostics),
                StatementKind::DeclareGlobal(declare_global) => {
                    visit_scope(&declare_global.body, diagnostics);
                }
                _ => {}
            }
        }
    }

    visit_scope(statements, diagnostics);
}

fn deduplicate_cyclic_alias_diagnostics(diagnostics: &mut Vec<Diagnostic>) {
    let mut seen = HashSet::new();
    diagnostics.retain(|diagnostic| {
        diagnostic.code.as_deref() != Some("cyclic-type-alias")
            || seen.insert((diagnostic.span.start, diagnostic.span.end))
    });
}

#[derive(Debug, Clone)]
struct ProjectTypeAlias {
    module: std::path::PathBuf,
    namespace: Vec<String>,
    declaration: TypeAliasDeclaration,
}

fn validate_project_type_alias_cycles(
    compile_time: &crate::compile_time::Context<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    use crate::project::{LinkedExport, LinkedProject, LinkedQuoteBinding, LinkedType};
    use std::collections::BTreeMap;

    fn collect_aliases(
        module: &std::path::Path,
        namespace: &[String],
        locals: &BTreeMap<String, LinkedExport>,
        aliases: &mut BTreeMap<String, ProjectTypeAlias>,
    ) {
        let prefix = format!("{}::", module.display());
        for (name, export) in locals {
            if let Some(LinkedType::TypeAlias {
                declaration,
                canonical,
            }) = &export.ty
            {
                if canonical.starts_with(&prefix) {
                    aliases
                        .entry(canonical.clone())
                        .or_insert_with(|| ProjectTypeAlias {
                            module: module.to_path_buf(),
                            namespace: namespace.to_vec(),
                            declaration: declaration.clone(),
                        });
                }
            }
            if let Some(namespace_export) = &export.namespace {
                let mut nested = namespace.to_vec();
                nested.push(name.clone());
                collect_aliases(module, &nested, &namespace_export.members, aliases);
            }
        }
    }

    fn alias_target(export: &LinkedExport, rest: &[Identifier]) -> Option<String> {
        let mut export = export;
        for segment in rest {
            export = export.namespace.as_ref()?.members.get(&segment.name)?;
        }
        match export.ty.as_ref()? {
            LinkedType::TypeAlias { canonical, .. } => Some(canonical.clone()),
            _ => None,
        }
    }

    fn local_export<'a>(
        module: &'a crate::project::LinkedModule,
        namespace: &[String],
        name: &str,
    ) -> Option<&'a LinkedExport> {
        let mut locals = &module.locals;
        for segment in namespace {
            locals = &locals.get(segment)?.namespace.as_ref()?.members;
        }
        locals.get(name)
    }

    fn binding_target(binding: LinkedQuoteBinding, rest: &[Identifier]) -> Option<String> {
        match binding {
            LinkedQuoteBinding::Named { import, .. } => alias_target(&import.export, rest),
            LinkedQuoteBinding::Namespace(import) => {
                let (first, rest) = rest.split_first()?;
                let export = import.module.exports.get(&first.name)?;
                alias_target(export, rest)
            }
            LinkedQuoteBinding::Standard { .. } => None,
        }
    }

    fn resolve_alias_reference(
        project: &LinkedProject,
        aliases: &BTreeMap<String, ProjectTypeAlias>,
        alias: &ProjectTypeAlias,
        path: &[Identifier],
    ) -> Option<String> {
        let first = path.first()?;
        if alias
            .declaration
            .type_parameters
            .iter()
            .any(|parameter| parameter.name.name == first.name)
        {
            return None;
        }
        let module = project.module(&alias.module)?;
        for depth in (1..=alias.namespace.len()).rev() {
            if let Some(export) = local_export(&module, &alias.namespace[..depth], &first.name) {
                let target = alias_target(export, &path[1..])?;
                return aliases.contains_key(&target).then_some(target);
            }
        }
        let target = binding_target(
            project.quote_scope_binding(&alias.module, &first.name)?,
            &path[1..],
        )?;
        aliases.contains_key(&target).then_some(target)
    }

    fn direct_alias_reference(type_node: &TypeNode) -> Option<Vec<Identifier>> {
        match &type_node.kind {
            TypeNodeKind::Named { name, .. } => Some(vec![name.clone()]),
            TypeNodeKind::Qualified { name, .. } => Some(name.segments.clone()),
            TypeNodeKind::Parenthesized(inner) => direct_alias_reference(inner),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn visit_aliases(
        name: &str,
        aliases: &BTreeMap<String, ProjectTypeAlias>,
        edges: &BTreeMap<String, String>,
        current_module: &std::path::Path,
        states: &mut BTreeMap<String, u8>,
        stack: &mut Vec<String>,
        reported: &mut std::collections::HashSet<String>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        states.insert(name.to_owned(), 1);
        stack.push(name.to_owned());
        if let Some(target) = edges.get(name) {
            match states.get(target).copied().unwrap_or(0) {
                0 => visit_aliases(
                    target,
                    aliases,
                    edges,
                    current_module,
                    states,
                    stack,
                    reported,
                    diagnostics,
                ),
                1 => {
                    let cycle_start = stack
                        .iter()
                        .position(|candidate| candidate == target)
                        .unwrap_or(0);
                    let mut cycle = stack[cycle_start..].to_vec();
                    cycle.push(target.clone());
                    for canonical in &cycle[..cycle.len() - 1] {
                        let alias = &aliases[canonical];
                        if alias.module != current_module || !reported.insert(canonical.clone()) {
                            continue;
                        }
                        diagnostics.push(Diagnostic::error_with_code(
                            alias.declaration.name.span,
                            "cyclic-type-alias",
                            format!("type alias cycle: {}", cycle.join(" -> ")),
                        ));
                    }
                }
                _ => {}
            }
        }
        stack.pop();
        states.insert(name.to_owned(), 2);
    }

    let scope = compile_time.declaration_scope();
    let mut aliases = BTreeMap::new();
    for module in scope.project.modules() {
        collect_aliases(&module.path, &[], &module.locals, &mut aliases);
    }
    let edges = aliases
        .iter()
        .filter_map(|(canonical, alias)| {
            let target = direct_alias_reference(&alias.declaration.type_node)
                .and_then(|path| resolve_alias_reference(scope.project, &aliases, alias, &path))?;
            Some((canonical.clone(), target))
        })
        .collect::<BTreeMap<_, _>>();
    let mut states = BTreeMap::new();
    let mut stack = Vec::new();
    let mut reported = std::collections::HashSet::new();
    for canonical in aliases.keys() {
        if states.get(canonical).copied().unwrap_or(0) == 0 {
            visit_aliases(
                canonical,
                &aliases,
                &edges,
                scope.path,
                &mut states,
                &mut stack,
                &mut reported,
                diagnostics,
            );
        }
    }
}

fn validate_heritage_declarations(
    statements: &[Statement],
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut declarations = Vec::new();
    let mut local = LocalHeritage::default();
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
                local.classes.insert(&class.name.name, class);
                let mut extends = Vec::new();
                let mut parents = Vec::new();
                if let Some(heritage) = &class.extends {
                    if let Some((name, span)) = class_heritage_name(heritage) {
                        extends.push((name.clone(), span));
                        parents.push((name, span));
                    }
                }
                parents.extend(class.implements.iter().filter_map(type_heritage_name));
                declarations.push(HeritageDeclaration {
                    name: class.name.name.clone(),
                    kind: HeritageDeclarationKind::Class,
                    transparent: false,
                    extends,
                    parents,
                    type_parameters: class
                        .type_parameters
                        .iter()
                        .map(|parameter| parameter.name.name.clone())
                        .collect(),
                });
            }
            StatementKind::Interface(interface) => {
                local
                    .interfaces
                    .entry(&interface.name.name)
                    .or_default()
                    .push(interface);
                let extends = interface
                    .extends
                    .iter()
                    .filter_map(type_heritage_name)
                    .collect::<Vec<_>>();
                declarations.push(HeritageDeclaration {
                    name: interface.name.name.clone(),
                    kind: HeritageDeclarationKind::Interface,
                    transparent: has_transparent_annotation(&interface.annotations, semantics),
                    extends: extends.clone(),
                    parents: extends,
                    type_parameters: interface
                        .type_parameters
                        .iter()
                        .map(|parameter| parameter.name.name.clone())
                        .collect(),
                });
            }
            StatementKind::Namespace(namespace) => {
                let mut path = String::new();
                for segment in &namespace.name.segments {
                    if !path.is_empty() {
                        path.push('.');
                    }
                    path.push_str(&segment.name);
                    local.namespaces.insert(path.clone());
                }
                validate_heritage_declarations(&namespace.body, semantics, diagnostics);
            }
            StatementKind::Import(import) => {
                if let Some(name) = &import.namespace_import {
                    local.namespaces.insert(name.name.clone());
                }
            }
            StatementKind::TypeAlias(alias) => {
                local.aliases.insert(&alias.name.name, alias);
            }
            StatementKind::DeclareGlobal(declare_global) => {
                validate_heritage_declarations(&declare_global.body, semantics, diagnostics);
            }
            _ => {}
        }
    }

    for declaration in &declarations {
        for (parent, span) in &declaration.parents {
            if !declaration.type_parameters.contains(parent)
                && local.namespaces.contains(parent)
                && !local.classes.contains_key(parent.as_str())
                && !local.interfaces.contains_key(parent.as_str())
            {
                diagnostics.push(Diagnostic::error_with_code(
                    *span,
                    "invalid-heritage",
                    format!("namespace `{parent}` cannot be a heritage target"),
                ));
            }
        }
        if declaration.transparent {
            continue;
        }
        let mut seen = HashSet::new();
        for (parent, span) in &declaration.parents {
            if !seen.insert(parent.as_str()) {
                diagnostics.push(Diagnostic::error(
                    *span,
                    format!(
                        "duplicate inherited type `{parent}` in `{}`",
                        declaration.name
                    ),
                ));
            }
        }
    }

    let declaration_indices = declarations
        .iter()
        .enumerate()
        .map(|(index, declaration)| (declaration.name.as_str(), index))
        .collect::<HashMap<_, _>>();
    for declaration in &declarations {
        if declaration.transparent {
            continue;
        }
        let mut seen = HashSet::new();
        for (parent, span) in &declaration.extends {
            if declaration.type_parameters.contains(parent) || !seen.insert(parent.as_str()) {
                continue;
            }
            let Some(parent_index) = declaration_indices.get(parent.as_str()).copied() else {
                continue;
            };
            let parent_kind = declarations[parent_index].kind;
            match (declaration.kind, parent_kind) {
                (HeritageDeclarationKind::Interface, HeritageDeclarationKind::Class) => {
                    diagnostics.push(Diagnostic::error_with_code(
                        *span,
                        "interface-extends-class",
                        format!(
                            "interface `{}` cannot extend class `{parent}`",
                            declaration.name
                        ),
                    ));
                }
                (HeritageDeclarationKind::Class, HeritageDeclarationKind::Interface) => {
                    diagnostics.push(Diagnostic::error_with_code(
                        *span,
                        "class-extends-interface",
                        format!(
                            "class `{}` cannot extend interface `{parent}`",
                            declaration.name
                        ),
                    ));
                }
                _ => {}
            }
        }
    }
    let mut states = vec![0_u8; declarations.len()];
    for index in 0..declarations.len() {
        if states[index] == 0 {
            visit_heritage(
                index,
                &declarations,
                &declaration_indices,
                &mut states,
                diagnostics,
            );
        }
    }
    for statement in statements {
        let statement = match &statement.kind {
            StatementKind::Export(ExportDeclaration {
                kind: ExportKind::Declaration(child) | ExportKind::DefaultDeclaration(child),
                ..
            }) => child,
            _ => statement,
        };
        match &statement.kind {
            StatementKind::Class(class) => {
                local.check_class(class, diagnostics);
                let outer = declaration_type_bindings(&class.type_parameters);
                for target in &class.implements {
                    local.check_parent_instance(target, &outer, semantics, diagnostics);
                }
            }
            StatementKind::TypeAlias(alias) => {
                local.check_parent_instance(
                    &alias.type_node,
                    &declaration_type_bindings(&alias.type_parameters),
                    semantics,
                    diagnostics,
                );
            }
            StatementKind::Interface(interface)
                if !has_transparent_annotation(&interface.annotations, semantics) =>
            {
                let outer = declaration_type_bindings(&interface.type_parameters);
                if interface.extends.len() > 1 {
                    local.check_inherited_members(interface, &outer, None, diagnostics);
                }
                for parent in &interface.extends {
                    local.check_parent_instance(parent, &outer, semantics, diagnostics);
                }
            }
            _ => {}
        }
    }

    for statement in statements {
        let statement = match &statement.kind {
            StatementKind::Export(ExportDeclaration {
                kind: ExportKind::Declaration(child) | ExportKind::DefaultDeclaration(child),
                ..
            }) => child,
            _ => statement,
        };
        let mut visitor = HeritageNestedVisitor {
            semantics,
            local: &local,
            diagnostics,
        };
        visit_statement_expressions(statement, &mut visitor);
        validate_heritage_nested_scopes(statement, semantics, diagnostics);
    }
}

fn validate_class_expression_heritage(
    class: &ClassExpression,
    local: &LocalHeritage<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let name = class
        .name
        .as_ref()
        .map_or("anonymous class", |identifier| identifier.name.as_str());
    let type_parameters = class
        .type_parameters
        .iter()
        .map(|parameter| parameter.name.name.as_str())
        .collect::<HashSet<_>>();
    let extends = class.extends.as_ref().and_then(class_heritage_name);
    if let Some((parent, span)) = &extends {
        if !type_parameters.contains(parent.as_str()) {
            let has_class_or_interface = local.classes.contains_key(parent.as_str())
                || local.interfaces.contains_key(parent.as_str());
            if local.namespaces.contains(parent) && !has_class_or_interface {
                diagnostics.push(Diagnostic::error_with_code(
                    *span,
                    "invalid-heritage",
                    format!("namespace `{parent}` cannot be a heritage target"),
                ));
            }
            if local.interfaces.contains_key(parent.as_str())
                && !local.classes.contains_key(parent.as_str())
            {
                diagnostics.push(Diagnostic::error_with_code(
                    *span,
                    "class-extends-interface",
                    format!("class `{name}` cannot extend interface `{parent}`"),
                ));
            }
        }
    }
    let mut parents = Vec::new();
    if let Some(parent) = extends {
        parents.push(parent);
    }
    parents.extend(class.implements.iter().filter_map(type_heritage_name));

    let mut seen = HashSet::new();
    for (parent, span) in &parents {
        if type_parameters.contains(parent.as_str()) {
            continue;
        }
        if !seen.insert(parent.as_str()) {
            diagnostics.push(Diagnostic::error(
                *span,
                format!("duplicate inherited type `{parent}` in `{name}`"),
            ));
        }
    }
}

fn validate_heritage_nested_scopes(
    statement: &Statement,
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let statement = match &statement.kind {
        StatementKind::Export(ExportDeclaration {
            kind: ExportKind::Declaration(child) | ExportKind::DefaultDeclaration(child),
            ..
        }) => child.as_ref(),
        _ => statement,
    };
    match &statement.kind {
        StatementKind::Function(function) => {
            validate_heritage_declarations(&function.body.statements, semantics, diagnostics);
        }
        StatementKind::Class(class) => {
            for member in &class.members {
                match &member.kind {
                    ClassMemberKind::Method(method) => validate_heritage_declarations(
                        &method.body.statements,
                        semantics,
                        diagnostics,
                    ),
                    ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                        if let Some(body) = &accessor.body {
                            validate_heritage_declarations(
                                &body.statements,
                                semantics,
                                diagnostics,
                            );
                        }
                    }
                    ClassMemberKind::Constructor(constructor) => validate_heritage_declarations(
                        &constructor.body.statements,
                        semantics,
                        diagnostics,
                    ),
                    ClassMemberKind::StaticBlock(block) => validate_heritage_declarations(
                        &block.body.statements,
                        semantics,
                        diagnostics,
                    ),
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
                        validate_heritage_declarations(&body.statements, semantics, diagnostics);
                    }
                }
            }
        }
        StatementKind::Macro(macro_declaration) => {
            validate_heritage_declarations(
                &macro_declaration.body.statements,
                semantics,
                diagnostics,
            );
        }
        StatementKind::Annotation(annotation) => {
            if let Some(constructor) = &annotation.constructor {
                validate_heritage_declarations(
                    &constructor.body.statements,
                    semantics,
                    diagnostics,
                );
            }
        }
        StatementKind::If(if_statement) => {
            validate_heritage_statement_scope(&if_statement.then_branch, semantics, diagnostics);
            if let Some(else_branch) = &if_statement.else_branch {
                validate_heritage_statement_scope(else_branch, semantics, diagnostics);
            }
        }
        StatementKind::While(while_statement) => {
            validate_heritage_statement_scope(&while_statement.body, semantics, diagnostics);
        }
        StatementKind::DoWhile(do_while_statement) => {
            validate_heritage_statement_scope(&do_while_statement.body, semantics, diagnostics);
        }
        StatementKind::For(for_statement) => {
            validate_heritage_statement_scope(&for_statement.body, semantics, diagnostics);
        }
        StatementKind::ForIn(for_in_statement) => {
            validate_heritage_statement_scope(&for_in_statement.body, semantics, diagnostics);
        }
        StatementKind::ForOf(for_of_statement) => {
            validate_heritage_statement_scope(&for_of_statement.body, semantics, diagnostics);
        }
        StatementKind::Try(try_statement) => {
            validate_heritage_declarations(&try_statement.body.statements, semantics, diagnostics);
            for clause in &try_statement.catch_clauses {
                validate_heritage_declarations(&clause.body.statements, semantics, diagnostics);
            }
            if let Some(finally_body) = &try_statement.finally_body {
                validate_heritage_declarations(&finally_body.statements, semantics, diagnostics);
            }
        }
        StatementKind::Block(block) => {
            validate_heritage_declarations(&block.statements, semantics, diagnostics);
        }
        StatementKind::Import(_)
        | StatementKind::Export(_)
        | StatementKind::Enum(_)
        | StatementKind::TypeAlias(_)
        | StatementKind::Namespace(_)
        | StatementKind::DeclareGlobal(_)
        | StatementKind::Variable(_)
        | StatementKind::Return(_)
        | StatementKind::Break(_)
        | StatementKind::Continue(_)
        | StatementKind::Using(_)
        | StatementKind::Expression(_)
        | StatementKind::Empty => {}
    }
}

fn validate_heritage_statement_scope(
    statement: &Statement,
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if let StatementKind::Block(block) = &statement.kind {
        validate_heritage_declarations(&block.statements, semantics, diagnostics);
    } else {
        validate_heritage_declarations(std::slice::from_ref(statement), semantics, diagnostics);
    }
}

#[derive(Default)]
struct LocalHeritage<'a> {
    interfaces: HashMap<&'a str, Vec<&'a InterfaceDeclaration>>,
    classes: HashMap<&'a str, &'a ClassDeclaration>,
    aliases: HashMap<&'a str, &'a TypeAliasDeclaration>,
    namespaces: HashSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ContractType {
    Named(String, Vec<Self>),
    Literal(&'static str, String),
    Parameter(Span),
    MethodParameter(usize),
    Deferred(Span),
}

impl ContractType {
    fn is_known(&self) -> bool {
        match self {
            Self::Deferred(_) => false,
            Self::Named(_, arguments) => arguments.iter().all(Self::is_known),
            _ => true,
        }
    }
}

type TypeBindings = HashMap<String, ContractType>;

fn declaration_type_bindings(parameters: &[TypeParameter]) -> TypeBindings {
    parameters
        .iter()
        .map(|parameter| {
            (
                parameter.name.name.clone(),
                ContractType::Parameter(parameter.span),
            )
        })
        .collect()
}

#[derive(PartialEq, Eq)]
enum InheritedMember {
    Property {
        writable: bool,
        value: ContractType,
    },
    Method {
        parameters: SignatureShape<ContractType>,
        result: ContractType,
    },
}

impl LocalHeritage<'_> {
    fn contract_type(&self, node: &TypeNode, bindings: &TypeBindings) -> ContractType {
        self.expand_type(node, bindings, &mut HashSet::new())
    }

    fn expand_type(
        &self,
        node: &TypeNode,
        bindings: &TypeBindings,
        aliases: &mut HashSet<Span>,
    ) -> ContractType {
        match &node.kind {
            TypeNodeKind::Parenthesized(inner) => self.expand_type(inner, bindings, aliases),
            TypeNodeKind::Array(element) => ContractType::Named(
                "Array".into(),
                vec![self.expand_type(element, bindings, aliases)],
            ),
            TypeNodeKind::Literal(literal) => {
                let (family, value) = match literal {
                    TypeLiteral::String(text) => ("String", text.value.clone()),
                    TypeLiteral::Boolean(value) => ("Boolean", value.to_string()),
                    TypeLiteral::Number(value) => {
                        let Ok(number) = value.replace('_', "").parse::<f64>() else {
                            return ContractType::Deferred(node.span);
                        };
                        (
                            "Number",
                            if number == 0.0 {
                                "0".into()
                            } else {
                                number.to_string()
                            },
                        )
                    }
                    TypeLiteral::BigInt(value) => ("BigInt", value.replace('_', "")),
                    TypeLiteral::Null => return ContractType::Named("null".into(), Vec::new()),
                    TypeLiteral::Undefined => {
                        return ContractType::Named("undefined".into(), Vec::new())
                    }
                };
                ContractType::Literal(family, value)
            }
            TypeNodeKind::NamedTupleElement {
                optional: false,
                type_node,
                ..
            } => self.expand_type(type_node, bindings, aliases),
            TypeNodeKind::Tuple(elements)
                if !elements.iter().any(|node| {
                    matches!(
                        &node.kind,
                        TypeNodeKind::Optional(_)
                            | TypeNodeKind::Rest(_)
                            | TypeNodeKind::NamedTupleElement { optional: true, .. }
                    )
                }) =>
            {
                ContractType::Named(
                    "[]".into(),
                    elements
                        .iter()
                        .map(|element| self.expand_type(element, bindings, aliases))
                        .collect(),
                )
            }
            TypeNodeKind::Named { name, arguments } => {
                if let Some(bound) = bindings.get(&name.name) {
                    return bound.clone();
                }
                let arguments: Vec<_> = arguments
                    .iter()
                    .map(|argument| self.expand_type(argument, bindings, aliases))
                    .collect();
                if let Some(alias) = self.aliases.get(name.name.as_str()) {
                    if alias.type_parameters.len() != arguments.len() || !aliases.insert(alias.span)
                    {
                        return ContractType::Deferred(node.span);
                    }
                    let inner = alias
                        .type_parameters
                        .iter()
                        .zip(arguments)
                        .map(|(parameter, value)| (parameter.name.name.clone(), value))
                        .collect();
                    let result = self.expand_type(&alias.type_node, &inner, aliases);
                    aliases.remove(&alias.span);
                    return result;
                }
                ContractType::Named(name.name.clone(), arguments)
            }
            _ => ContractType::Deferred(node.span),
        }
    }

    fn instance_bindings(
        &self,
        parameters: &[TypeParameter],
        arguments: &[ContractType],
    ) -> TypeBindings {
        let mut bindings = TypeBindings::new();
        for (index, parameter) in parameters.iter().enumerate() {
            let value = arguments
                .get(index)
                .cloned()
                .or_else(|| {
                    parameter
                        .default
                        .as_ref()
                        .map(|node| self.contract_type(node, &bindings))
                })
                .unwrap_or(ContractType::Parameter(parameter.span));
            bindings.insert(parameter.name.name.clone(), value);
        }
        bindings
    }

    fn definitely_not_assignable(&self, source: &ContractType, target: &ContractType) -> bool {
        let scalar = |name: &str| {
            matches!(
                name,
                "Number" | "String" | "BigInt" | "Boolean" | "Symbol" | "null" | "undefined"
            )
        };
        match (source, target) {
            (ContractType::Literal(left, first), ContractType::Literal(right, second)) => {
                return left != right || first != second
            }
            (ContractType::Literal(family, _), ContractType::Named(name, _)) => {
                return name == "never" || (scalar(name) && name != family)
            }
            (ContractType::Named(name, _), ContractType::Literal(_, _)) => {
                return scalar(name) || name == "unknown"
            }
            _ => {}
        }
        let (ContractType::Named(source, source_args), ContractType::Named(target, target_args)) =
            (source, target)
        else {
            return false;
        };
        if source == target {
            if matches!(source.as_str(), "ReadonlyArray" | "Promise")
                && source_args.len() == target_args.len()
            {
                return source_args
                    .iter()
                    .zip(target_args)
                    .any(|(left, right)| self.definitely_not_assignable(left, right));
            }
            if matches!(source.as_str(), "Array" | "[]") && source_args.len() == target_args.len() {
                return source_args.iter().zip(target_args).any(|(left, right)| {
                    self.definitely_not_assignable(left, right)
                        || self.definitely_not_assignable(right, left)
                });
            }
            return source == "[]" && source_args.len() != target_args.len();
        }
        if source == "never" || target == "unknown" {
            return false;
        }
        if (scalar(source) || source == "unknown") && (scalar(target) || target == "never") {
            return true;
        }
        if (scalar(source) && self.classes.contains_key(target.as_str()))
            || (scalar(target) && self.classes.contains_key(source.as_str()))
        {
            return true;
        }
        if self.classes.contains_key(target.as_str()) {
            let mut current = source.clone();
            let mut visited = HashSet::new();
            while let Some(class) = self.classes.get(current.as_str()) {
                if current == *target || !visited.insert(current.clone()) {
                    return false;
                }
                match &class.extends {
                    None => return true,
                    Some(parent) => match class_heritage_name(parent) {
                        Some((name, _)) => current = name,
                        None => return false,
                    },
                }
            }
        }
        false
    }

    fn incompatible(&self, first: &InheritedMember, second: &InheritedMember) -> bool {
        match (first, second) {
            (
                InheritedMember::Property {
                    writable: first_writable,
                    value: first,
                },
                InheritedMember::Property {
                    writable: second_writable,
                    value: second,
                },
            ) => {
                let distinct_nominal = match (first, second) {
                    (ContractType::Named(left, _), ContractType::Named(right, _))
                        if left != right =>
                    {
                        self.is_nominal(left) && self.is_nominal(right)
                    }
                    _ => false,
                };
                (*first_writable && *second_writable && distinct_nominal)
                    || (*first_writable && self.definitely_not_assignable(first, second))
                    || (*second_writable && self.definitely_not_assignable(second, first))
            }
            (
                InheritedMember::Method {
                    parameters: first_params,
                    result: first,
                },
                InheritedMember::Method {
                    parameters: second_params,
                    result: second,
                },
            ) => {
                first_params == second_params
                    && first_params
                        .parameters
                        .iter()
                        .filter_map(|parameter| parameter.type_key.as_ref())
                        .all(ContractType::is_known)
                    && first_params
                        .type_parameters
                        .iter()
                        .flat_map(|parameter| [&parameter.constraint, &parameter.default])
                        .flatten()
                        .all(ContractType::is_known)
                    && self.definitely_not_assignable(first, second)
                    && self.definitely_not_assignable(second, first)
            }
            _ => true,
        }
    }

    fn is_nominal(&self, name: &str) -> bool {
        self.classes.contains_key(name)
            || self.interfaces.get(name).is_some_and(|declarations| {
                declarations.iter().all(|interface| {
                    interface.annotations.is_empty()
                        && interface.type_computation.is_none()
                        && interface.members.iter().all(|member| {
                            !matches!(
                                member.kind,
                                InterfaceMemberKind::CallSignature(_)
                                    | InterfaceMemberKind::ConstructSignature(_)
                                    | InterfaceMemberKind::Return(_)
                            )
                        })
                })
            })
    }

    fn interface_member(
        &self,
        member: &InterfaceMember,
        bindings: &TypeBindings,
    ) -> Option<(String, InheritedMember)> {
        let (name, shape) = match &member.kind {
            InterfaceMemberKind::Field(field) => (
                &field.name,
                InheritedMember::Property {
                    writable: !field.modifiers.is_readonly,
                    value: self.contract_type(&field.type_node, bindings),
                },
            ),
            InterfaceMemberKind::Getter(method) | InterfaceMemberKind::Setter(method) => {
                let setter = matches!(&member.kind, InterfaceMemberKind::Setter(_));
                let node = if setter {
                    method.parameters.first()?.type_node.as_ref()?
                } else {
                    method.return_type.as_ref()?
                };
                (
                    &method.name,
                    InheritedMember::Property {
                        writable: setter,
                        value: self.contract_type(node, bindings),
                    },
                )
            }
            InterfaceMemberKind::Method(method) => {
                let mut inner = bindings.clone();
                for (index, parameter) in method.type_parameters.iter().enumerate() {
                    inner.insert(
                        parameter.name.name.clone(),
                        ContractType::MethodParameter(index),
                    );
                }
                let parameters =
                    parameter_signature(&method.type_parameters, &method.parameters, |node| {
                        self.contract_type(node, &inner)
                    });
                (
                    &method.name,
                    InheritedMember::Method {
                        parameters,
                        result: method
                            .return_type
                            .as_ref()
                            .map(|node| self.contract_type(node, &inner))
                            .unwrap_or(ContractType::Deferred(method.span)),
                    },
                )
            }
            _ => return None,
        };
        Some((member_name_key(name)?, shape))
    }

    fn collect_parent_members(
        &self,
        parent: &TypeNode,
        outer: &TypeBindings,
        active: &mut HashSet<Span>,
        visited: &mut HashSet<(Span, Vec<ContractType>)>,
        members: &mut Vec<(String, InheritedMember)>,
    ) {
        let ContractType::Named(name, arguments) = self.contract_type(parent, outer) else {
            return;
        };
        let Some(parents) = self.interfaces.get(name.as_str()) else {
            return;
        };
        for interface in parents {
            if !active.insert(interface.span) {
                continue;
            }
            let bindings = self.instance_bindings(&interface.type_parameters, &arguments);
            let instance = interface
                .type_parameters
                .iter()
                .map(|parameter| bindings[&parameter.name.name].clone())
                .collect();
            if visited.insert((interface.span, instance)) {
                members.extend(
                    interface
                        .members
                        .iter()
                        .filter_map(|member| self.interface_member(member, &bindings)),
                );
                for base in &interface.extends {
                    self.collect_parent_members(base, &bindings, active, visited, members);
                }
            }
            active.remove(&interface.span);
        }
    }

    fn check_parent_instance(
        &self,
        target: &TypeNode,
        outer: &TypeBindings,
        semantics: &AnnotationSemantics,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let ContractType::Named(name, arguments) = self.contract_type(target, outer) else {
            return;
        };
        let Some(parents) = self.interfaces.get(name.as_str()) else {
            return;
        };
        for interface in parents {
            if interface.extends.len() > 1
                && !interface.type_parameters.is_empty()
                && !has_transparent_annotation(&interface.annotations, semantics)
            {
                let bindings = self.instance_bindings(&interface.type_parameters, &arguments);
                self.check_inherited_members(interface, &bindings, Some(target.span), diagnostics);
            }
        }
    }

    fn check_inherited_members(
        &self,
        interface: &InterfaceDeclaration,
        outer: &TypeBindings,
        use_site: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut inherited: HashMap<String, Vec<InheritedMember>> = HashMap::new();
        let mut reported = HashSet::new();
        let mut visited = HashSet::new();
        for parent in &interface.extends {
            let mut members = Vec::new();
            self.collect_parent_members(
                parent,
                outer,
                &mut HashSet::from([interface.span]),
                &mut visited,
                &mut members,
            );
            for (name, member) in &members {
                if inherited.get(name).is_some_and(|previous| {
                    previous
                        .iter()
                        .any(|other| self.incompatible(member, other))
                }) && reported.insert(name.clone())
                {
                    diagnostics.push(Diagnostic::error_with_code(use_site.unwrap_or(parent.span), "inherited-member-conflict",
                        format!("incompatible inherited contracts for member `{name}` in interface `{}`", interface.name.name)));
                }
            }
            for (name, member) in members {
                inherited.entry(name).or_default().push(member);
            }
        }
    }

    fn static_members<'b>(
        &'b self,
        mut class: &'b ClassDeclaration,
        name: &str,
    ) -> Option<Vec<&'b ClassMemberKind>> {
        let mut visited = HashSet::new();
        loop {
            if !visited.insert(class.span) {
                return None;
            }
            let members: Vec<_> = class
                .members
                .iter()
                .filter_map(|member| {
                    let (modifiers, key) = match &member.kind {
                        ClassMemberKind::Field(field) => (&field.modifiers, &field.name),
                        ClassMemberKind::Method(method) => (&method.modifiers, &method.name),
                        ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                            (&accessor.modifiers, &accessor.name)
                        }
                        _ => return None,
                    };
                    (modifiers.is_static && member_name_key(key).as_deref() == Some(name))
                        .then_some(&member.kind)
                })
                .collect();
            if members.is_empty()
                && (self.namespaces.contains(&class.name.name) || !class.annotations.is_empty())
            {
                return None;
            }
            if !members.is_empty() || class.extends.is_none() {
                return Some(members);
            }
            let (parent, _) = class_heritage_name(class.extends.as_ref()?)?;
            class = self.classes.get(parent.as_str())?;
        }
    }

    fn check_static_contract(
        &self,
        class: &ClassDeclaration,
        interface: &InterfaceDeclaration,
        bindings: &TypeBindings,
        span: Span,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        for member in &interface.members {
            let (key, optional) = match &member.kind {
                InterfaceMemberKind::Field(field) => (&field.name, field.optional),
                InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) => (&method.name, method.optional),
                _ => continue,
            };
            let Some(name) = member_name_key(key) else {
                continue;
            };
            if name == "prototype" {
                continue;
            }
            let Some(candidates) = self.static_members(class, &name) else {
                continue;
            };
            if candidates.is_empty() && optional {
                continue;
            }
            let compatible = |actual: Option<&TypeNode>, required: Option<&TypeNode>, writable| {
                let (Some(actual), Some(required)) = (actual, required) else {
                    return true;
                };
                let actual = self.contract_type(actual, &TypeBindings::new());
                let required = self.contract_type(required, bindings);
                if writable {
                    !self.definitely_not_assignable(&required, &actual)
                } else {
                    !self.definitely_not_assignable(&actual, &required)
                }
            };
            let property = |ty: Option<&TypeNode>, writable: bool| {
                candidates.iter().any(|candidate| match candidate {
                    ClassMemberKind::Field(field) => {
                        let inferred_family = if field.type_node.is_none() {
                            field
                                .initializer
                                .as_ref()
                                .and_then(|value| match value.kind {
                                    ExpressionKind::NumberLiteral(_) => Some("Number"),
                                    ExpressionKind::StringLiteral(_) => Some("String"),
                                    ExpressionKind::BooleanLiteral(_) => Some("Boolean"),
                                    ExpressionKind::BigIntLiteral(_) => Some("BigInt"),
                                    _ => None,
                                })
                        } else {
                            None
                        };
                        let wrong_family = inferred_family.zip(ty).is_some_and(|(family, ty)| {
                            let required = self.contract_type(ty, bindings);
                            if let ContractType::Literal(required_family, _) = required {
                                return family != required_family;
                            }
                            let actual = ContractType::Named(family.into(), Vec::new());
                            if writable {
                                self.definitely_not_assignable(&required, &actual)
                            } else {
                                self.definitely_not_assignable(&actual, &required)
                            }
                        });
                        access_key(field.modifiers.access) == 0
                            && (!writable || !field.modifiers.is_readonly)
                            && (optional || !field.optional)
                            && !wrong_family
                            && compatible(field.type_node.as_ref(), ty, writable)
                    }
                    ClassMemberKind::Getter(getter) => {
                        !writable
                            && access_key(getter.modifiers.access) == 0
                            && compatible(getter.return_type.as_ref(), ty, false)
                    }
                    ClassMemberKind::Setter(setter) => {
                        writable
                            && access_key(setter.modifiers.access) == 0
                            && compatible(
                                setter
                                    .parameters
                                    .first()
                                    .and_then(|parameter| parameter.type_node.as_ref()),
                                ty,
                                true,
                            )
                    }
                    _ => false,
                })
            };
            let satisfied = match &member.kind {
                InterfaceMemberKind::Field(field) => {
                    property(Some(&field.type_node), false)
                        && (field.modifiers.is_readonly || property(Some(&field.type_node), true))
                }
                InterfaceMemberKind::Getter(getter) => property(getter.return_type.as_ref(), false),
                InterfaceMemberKind::Setter(setter) => property(
                    setter
                        .parameters
                        .first()
                        .and_then(|parameter| parameter.type_node.as_ref()),
                    true,
                ),
                InterfaceMemberKind::Method(required) => candidates.iter().any(|candidate| {
                    let ClassMemberKind::Method(actual) = candidate else {
                        return false;
                    };
                    if access_key(actual.modifiers.access) != 0 {
                        return false;
                    }
                    let minimum = |parameters: &[Parameter]| {
                        parameters
                            .iter()
                            .rposition(|parameter| {
                                !parameter.optional && parameter.default_value.is_none()
                            })
                            .map_or(0, |index| index + 1)
                    };
                    actual.parameters.len() >= required.parameters.len()
                        && minimum(&actual.parameters) <= minimum(&required.parameters)
                        && actual.parameters.iter().zip(&required.parameters).all(
                            |(actual, required)| {
                                compatible(
                                    actual.type_node.as_ref(),
                                    required.type_node.as_ref(),
                                    true,
                                )
                            },
                        )
                        && compatible(
                            actual.return_type.as_ref(),
                            required.return_type.as_ref(),
                            false,
                        )
                }),
                _ => continue,
            };
            if !satisfied {
                diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "implements-static-member",
                    format!(
                        "class `{}` must provide compatible public static member `{name}` for `{}`",
                        class.name.name, interface.name.name
                    ),
                ));
            }
        }
    }

    fn check_class(&self, class: &ClassDeclaration, diagnostics: &mut Vec<Diagnostic>) {
        let binds = |name: &str| {
            class
                .type_parameters
                .iter()
                .any(|parameter| parameter.name.name == name)
        };
        if !class
            .members
            .iter()
            .any(|member| matches!(member.kind, ClassMemberKind::Constructor(_)))
        {
            if let Some((name, span)) = class.extends.as_ref().and_then(class_heritage_name) {
                let private = self.classes.get(name.as_str()).is_some_and(|base| {
                    base.members.iter().any(|member| matches!(&member.kind,
                        ClassMemberKind::Constructor(ctor) if ctor.modifiers.access == Some(AccessModifier::Private)))
                });
                if !binds(&name) && private {
                    diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "inaccessible-constructor",
                        format!("implicit constructor cannot call private constructor of `{name}`"),
                    ));
                }
            }
        }
        for contract in &class.implements {
            let TypeNodeKind::Named { name, arguments } = &contract.kind else {
                continue;
            };
            if binds(&name.name) {
                continue;
            }
            let Some(interfaces) = self.interfaces.get(name.name.as_str()) else {
                continue;
            };
            for interface in interfaces {
                if interface
                    .members
                    .iter()
                    .any(|member| matches!(member.kind, InterfaceMemberKind::CallSignature(_)))
                {
                    diagnostics.push(Diagnostic::error_with_code(
                        contract.span,
                        "implements-call-signature",
                        format!(
                            "instances of class `{}` do not provide the call signature of `{}`",
                            class.name.name, name.name
                        ),
                    ));
                }
                if interface
                    .members
                    .iter()
                    .any(|member| matches!(member.kind, InterfaceMemberKind::ConstructSignature(_)))
                {
                    let outer = declaration_type_bindings(&class.type_parameters);
                    let arguments: Vec<_> = arguments
                        .iter()
                        .map(|node| self.contract_type(node, &outer))
                        .collect();
                    let bindings = self.instance_bindings(&interface.type_parameters, &arguments);
                    self.check_static_contract(
                        class,
                        interface,
                        &bindings,
                        contract.span,
                        diagnostics,
                    );
                }
            }
        }
    }
}

fn visit_heritage(
    index: usize,
    declarations: &[HeritageDeclaration],
    declaration_indices: &HashMap<&str, usize>,
    states: &mut [u8],
    diagnostics: &mut Vec<Diagnostic>,
) {
    states[index] = 1;
    for (parent, span) in &declarations[index].parents {
        if declarations[index].type_parameters.contains(parent) {
            continue;
        }
        let Some(parent_index) = declaration_indices.get(parent.as_str()).copied() else {
            continue;
        };
        if states[parent_index] == 1 {
            diagnostics.push(Diagnostic::error(
                *span,
                format!("circular inheritance involving `{parent}`"),
            ));
        } else if states[parent_index] == 0 {
            visit_heritage(
                parent_index,
                declarations,
                declaration_indices,
                states,
                diagnostics,
            );
        }
    }
    states[index] = 2;
}

fn class_heritage_name(heritage: &ClassHeritage) -> Option<(String, Span)> {
    match heritage {
        ClassHeritage::Type(type_node) => type_heritage_name(type_node),
        ClassHeritage::Expression(expression) => expression_heritage_name(expression),
    }
}

fn type_heritage_name(type_node: &TypeNode) -> Option<(String, Span)> {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => Some((name.name.clone(), name.span)),
        TypeNodeKind::Parenthesized(inner) => type_heritage_name(inner),
        TypeNodeKind::Qualified { name, .. } => Some((
            name.segments
                .iter()
                .map(|segment| segment.name.as_str())
                .collect::<Vec<_>>()
                .join("."),
            type_node.span,
        )),
        _ => None,
    }
}

fn expression_heritage_name(expression: &Expression) -> Option<(String, Span)> {
    match &expression.kind {
        ExpressionKind::Identifier(identifier) => Some((identifier.name.clone(), identifier.span)),
        ExpressionKind::Parenthesized(inner) => expression_heritage_name(inner),
        _ => None,
    }
}

fn has_transparent_annotation(annotations: &[Annotation], semantics: &AnnotationSemantics) -> bool {
    annotations.iter().any(|annotation| {
        semantics.is_builtin_macro_annotation(annotation, BuiltinMacro::Transparent)
    })
}

#[derive(Debug, Clone, Copy, Default)]
struct YieldContext {
    generator: bool,
    match_target: bool,
    generator_finally: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TypeComputationFlow {
    Returns,
    FallsThrough,
}

#[derive(Default)]
struct Validator<'a> {
    diagnostics: Vec<Diagnostic>,
    interface_depth: usize,
    infer_allowed: usize,
    wildcard_allowed: usize,
    annotation_value_depth: usize,
    in_macro: bool,
    semantics: AnnotationSemantics,
    match_subject_scopes: Vec<HashMap<String, Option<MatchSubjectDomain>>>,
    match_enums: HashMap<String, MatchEnumDomain>,
    static_paths: ConstantStrings<'a>,
    module_expression_strings: ModuleExpressionStrings,
}

impl Validator<'_> {
    fn error(&mut self, span: Span, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error(span, message));
    }

    fn error_with_code(&mut self, span: Span, code: impl Into<String>, message: impl Into<String>) {
        self.diagnostics
            .push(Diagnostic::error_with_code(span, code, message));
    }

    fn push_match_subject_scope(&mut self) {
        self.match_subject_scopes.push(HashMap::new());
    }

    fn pop_match_subject_scope(&mut self) {
        if self.match_subject_scopes.len() > 1 {
            self.match_subject_scopes.pop();
        }
    }

    fn match_subject_domain_for_type(&self, type_node: &TypeNode) -> Option<MatchSubjectDomain> {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } if arguments.is_empty() => self
                .match_enums
                .get(&name.name)
                .cloned()
                .map(MatchSubjectDomain::Enum)
                .or(match name.name.as_str() {
                    "Number" => Some(MatchSubjectDomain::Number),
                    "String" => Some(MatchSubjectDomain::String),
                    "Boolean" => Some(MatchSubjectDomain::Boolean),
                    _ => None,
                }),
            TypeNodeKind::Qualified { name, arguments } if arguments.is_empty() => self
                .match_enums
                .get(&entity_name_key(name))
                .cloned()
                .map(MatchSubjectDomain::Enum),
            TypeNodeKind::Parenthesized(inner) => self.match_subject_domain_for_type(inner),
            _ => None,
        }
    }

    fn match_subject_domain_for_expression(
        &self,
        expression: &Expression,
    ) -> Option<MatchSubjectDomain> {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => {
                for scope in self.match_subject_scopes.iter().rev() {
                    if let Some(domain) = scope.get(&identifier.name) {
                        return domain.clone();
                    }
                }
                None
            }
            ExpressionKind::Parenthesized(inner) => self.match_subject_domain_for_expression(inner),
            ExpressionKind::NumberLiteral(_) => Some(MatchSubjectDomain::Number),
            ExpressionKind::StringLiteral(_) => Some(MatchSubjectDomain::String),
            ExpressionKind::BooleanLiteral(_) => Some(MatchSubjectDomain::Boolean),
            ExpressionKind::Template(template) if template.expressions.is_empty() => {
                Some(MatchSubjectDomain::String)
            }
            _ => None,
        }
    }

    fn declare_match_binding(&mut self, pattern: &BindingPattern, type_node: Option<&TypeNode>) {
        let domain = match pattern {
            BindingPattern::Identifier(_) => {
                type_node.and_then(|type_node| self.match_subject_domain_for_type(type_node))
            }
            BindingPattern::Array(_) => None,
        };
        let mut names = Vec::new();
        binding_pattern_names(pattern, &mut names);
        for name in names {
            self.declare_match_name(name, domain.clone());
        }
    }

    fn declare_match_name(&mut self, name: String, domain: Option<MatchSubjectDomain>) {
        if let Some(scope) = self.match_subject_scopes.last_mut() {
            scope.insert(name, domain);
        }
    }

    fn binding_pattern_names(pattern: &BindingPattern) -> Vec<String> {
        let mut names = Vec::new();
        binding_pattern_names(pattern, &mut names);
        names
    }

    fn parameter_binding_names(parameters: &[Parameter]) -> Vec<String> {
        let mut names = Vec::new();
        for parameter in parameters {
            binding_pattern_names(&parameter.pattern, &mut names);
        }
        names
    }

    fn initializer_directly_references(expression: &Expression, name: &str) -> bool {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => identifier.name == name,
            ExpressionKind::Parenthesized(inner) => {
                Self::initializer_directly_references(inner, name)
            }
            _ => false,
        }
    }

    fn check_match_literal_domains(&mut self, pattern: &Pattern, domain: &MatchSubjectDomain) {
        match &pattern.kind {
            PatternKind::Literal(literal) if !literal_intersects_domain(domain, literal) => {
                self.error_with_code(
                    pattern.span,
                    "unreachable-match-arm",
                    format!(
                        "match pattern cannot match subject type `{}`",
                        domain.label()
                    ),
                );
            }
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.check_match_literal_domains(alternative, domain);
                }
            }
            PatternKind::Rest(inner) => self.check_match_literal_domains(inner, domain),
            _ => {}
        }
    }

    fn check_match_reachability(
        &mut self,
        match_expression: &MatchExpression,
        subject_domain: Option<&MatchSubjectDomain>,
    ) {
        let mut covered = Vec::new();
        let mut covered_all = false;
        for arm in &match_expression.arms {
            if covered_all {
                self.diagnostics.push(Diagnostic::error_with_code(
                    arm.pattern.span,
                    "unreachable-match-arm",
                    "unreachable match arm after an unguarded catch-all pattern",
                ));
                continue;
            }

            if arm.guard.is_none() {
                if let Some(domain) = subject_domain {
                    self.check_match_literal_domains(&arm.pattern, domain);
                }
            }

            let mut duplicate_keys = Vec::new();
            collect_pattern_duplicate_keys(&arm.pattern, &mut duplicate_keys);
            let mut seen_in_arm = HashSet::new();
            for (key, span) in duplicate_keys {
                if !seen_in_arm.insert(key) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "duplicate-match-pattern",
                        "duplicate match pattern in the same arm",
                    ));
                }
            }
            let alternatives = pattern_coverage_alternatives(&arm.pattern, &self.match_enums);
            if arm.guard.is_none() {
                for (span, coverage) in &alternatives {
                    if coverage_covered_by_previous(&covered, coverage) {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            *span,
                            "duplicate-match-pattern",
                            "match pattern is already covered by an earlier arm",
                        ));
                    }
                }
                let catch_all = alternatives
                    .iter()
                    .any(|(_, coverage)| matches!(coverage, MatchCoverage::Any));
                covered.extend(alternatives.into_iter().map(|(_, coverage)| coverage));
                if catch_all {
                    covered_all = true;
                }
            }
        }
    }

    fn check_type_match_reachability(&mut self, match_expression: &TypeMatchExpression) {
        let mut covered = HashSet::new();
        let mut covered_all = false;
        for arm in &match_expression.arms {
            if covered_all {
                self.diagnostics.push(Diagnostic::error_with_code(
                    arm.pattern.span,
                    "unreachable-match-arm",
                    "unreachable type match arm after an unguarded wildcard pattern",
                ));
                continue;
            }

            let mut keys = Vec::new();
            let mut catch_all = false;
            collect_type_pattern_coverage(&arm.pattern, &mut keys, &mut catch_all);
            let mut seen_in_arm = HashSet::new();
            for (key, span) in keys {
                if !seen_in_arm.insert(key.clone()) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "duplicate-match-pattern",
                        "duplicate type match pattern in the same arm",
                    ));
                } else if arm.guard.is_none() && !covered.insert(key) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "duplicate-match-pattern",
                        "type match pattern is already covered by an earlier arm",
                    ));
                }
            }
            if arm.guard.is_none() && catch_all {
                covered_all = true;
            }
        }
    }

    fn default_export_limit(&mut self, statements: &[Statement]) {
        let mut seen_default_export = false;
        let mut exported_names = HashSet::new();

        for statement in statements {
            let StatementKind::Export(export) = &statement.kind else {
                continue;
            };

            match &export.kind {
                ExportKind::DefaultDeclaration(_) | ExportKind::DefaultExpression(_) => {
                    if seen_default_export {
                        self.error(
                            statement.span,
                            "a module may contain at most one `export default`",
                        );
                    } else {
                        seen_default_export = true;
                    }
                    exported_names.insert("default".to_owned());
                }
                ExportKind::Declaration(declaration) => {
                    for name in declaration_export_names(declaration) {
                        if !exported_names.insert(name.clone()) {
                            self.error(statement.span, format!("duplicate export name `{name}`"));
                        }
                    }
                }
                ExportKind::Named { specifiers, .. } => {
                    for specifier in specifiers {
                        let name = specifier.exported.as_ref().unwrap_or(&specifier.local);
                        let name = module_export_name_value(name);
                        if name == "default" {
                            if seen_default_export {
                                self.error(
                                    specifier.span,
                                    "a module may contain at most one `export default`",
                                );
                            } else {
                                seen_default_export = true;
                            }
                        }
                        if !exported_names.insert(name.clone()) {
                            self.error(specifier.span, format!("duplicate export name `{name}`"));
                        }
                    }
                }
                ExportKind::All {
                    namespace: Some(namespace),
                    ..
                } => {
                    let name = module_export_name_value(namespace);
                    if name == "default" {
                        if seen_default_export {
                            self.error(
                                statement.span,
                                "a module may contain at most one `export default`",
                            );
                        } else {
                            seen_default_export = true;
                        }
                    }
                    if !exported_names.insert(name.clone()) {
                        self.error(statement.span, format!("duplicate export name `{name}`"));
                    }
                }
                ExportKind::All {
                    namespace: None, ..
                } => {}
            }
        }
    }

    fn statements(
        &mut self,
        statements: &[Statement],
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.static_paths.push_scope(statements);
        for statement in statements {
            let declaration = match &statement.kind {
                StatementKind::Export(export) => match &export.kind {
                    ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => inner,
                    _ => continue,
                },
                _ => statement,
            };
            if matches!(
                declaration.kind,
                StatementKind::Function(_)
                    | StatementKind::Class(_)
                    | StatementKind::Enum(_)
                    | StatementKind::Namespace(_)
                    | StatementKind::Variable(_)
            ) {
                if let Some(scope) = self.match_subject_scopes.last_mut() {
                    for name in declaration_export_names(declaration) {
                        scope.entry(name).or_insert(None);
                    }
                }
            }
        }
        for statement in statements {
            self.statement(statement, context, in_trailing_closure);
        }
        self.static_paths.pop_scope();
    }

    fn statement(
        &mut self,
        statement: &Statement,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        let declaration = match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => inner,
                _ => statement,
            },
            _ => statement,
        };
        if !matches!(
            declaration.kind,
            StatementKind::Interface(_) | StatementKind::Enum(_)
        ) {
            if let Some(span) = self.transparent_annotation_span(statement) {
                self.error(
                    span,
                    "`@Transparent` is only allowed on interface declarations or enum declarations",
                );
            }
        }

        if let StatementKind::Variable(variable) = &statement.kind {
            for declaration in &variable.declarations {
                if let Some(initializer) = &declaration.initializer {
                    let mut reported = HashSet::new();
                    for name in Self::binding_pattern_names(&declaration.pattern) {
                        if Self::initializer_directly_references(initializer, &name)
                            && reported.insert(name.clone())
                        {
                            self.error_with_code(
                                initializer.span,
                                "uninitialized-binding-trap",
                                format!(
                                    "reading `{name}` before its initializer completes is a Trap"
                                ),
                            );
                        }
                    }
                }
            }
        }

        match &statement.kind {
            StatementKind::Import(_) | StatementKind::Empty => {}
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    self.statement(inner, context, in_trailing_closure);
                }
                ExportKind::DefaultExpression(expression) => {
                    self.expression(expression, context, in_trailing_closure);
                }
                ExportKind::Named { .. } | ExportKind::All { .. } => {}
            },
            StatementKind::Function(function) => {
                self.function_declaration(function, context, in_trailing_closure);
            }
            StatementKind::Class(class) => {
                self.class(class, context, in_trailing_closure);
            }
            StatementKind::Enum(enum_declaration) => {
                self.type_parameters(&enum_declaration.type_parameters);
                let transparent =
                    self.annotations_contain_transparent(&enum_declaration.annotations);
                let category = enum_declaration.category(transparent);
                if let Some(message) = category.diagnostic() {
                    self.error_with_code(enum_declaration.span, "enum-category", message);
                    return;
                }
                if category == EnumCategory::Transparent {
                    for (_, member_type) in enum_declaration.type_members() {
                        self.type_node(member_type);
                    }
                } else if category == EnumCategory::Constant {
                    let values = crate::pattern_values::enum_values(enum_declaration);
                    let mut follows_string = false;
                    for member in &enum_declaration.members {
                        if member.initializer.is_some() {
                            follows_string = values
                                .get(member.name.name.as_str())
                                .is_some_and(|value| value.is_string());
                        } else if follows_string {
                            self.error_with_code(member.name.span, "enum-initializer", "an enum member after a string-valued member requires an explicit initializer");
                        }
                    }
                }
                for member in &enum_declaration.members {
                    if let Some(fields) = &member.fields {
                        for field in fields {
                            self.type_node(&field.type_node);
                        }
                    }
                    if let Some(initializer) = &member.initializer {
                        self.expression(initializer, context, in_trailing_closure);
                    }
                }
            }
            StatementKind::Interface(interface) => {
                self.interface(interface, context, in_trailing_closure);
            }
            StatementKind::TypeAlias(type_alias) => {
                self.type_parameters(&type_alias.type_parameters);
                self.type_node(&type_alias.type_node);
            }
            StatementKind::Namespace(namespace) => {
                self.push_match_subject_scope();
                self.statements(&namespace.body, context, in_trailing_closure);
                self.pop_match_subject_scope();
            }
            StatementKind::Annotation(annotation) => {
                if let Some(constructor) = &annotation.constructor {
                    self.push_match_subject_scope();
                    self.parameters(&constructor.parameters, context, in_trailing_closure);
                    self.statements(&constructor.body.statements, YieldContext::default(), false);
                    self.pop_match_subject_scope();
                }
            }
            StatementKind::Macro(macro_declaration) => {
                let outer_in_macro = std::mem::replace(&mut self.in_macro, true);
                self.push_match_subject_scope();
                self.type_parameters(&macro_declaration.type_parameters);
                self.parameters(&macro_declaration.parameters, context, in_trailing_closure);
                if let Some(return_type) = &macro_declaration.return_type {
                    self.type_node(return_type);
                }
                self.statements(
                    &macro_declaration.body.statements,
                    YieldContext::default(),
                    false,
                );
                self.pop_match_subject_scope();
                self.in_macro = outer_in_macro;
            }
            StatementKind::DeclareGlobal(declare_global) => {
                self.statements(&declare_global.body, context, in_trailing_closure);
            }
            StatementKind::Variable(variable) => {
                self.variable(variable, context, in_trailing_closure)
            }
            StatementKind::Return(return_statement) => {
                if let Some(argument) = &return_statement.argument {
                    self.expression(argument, context, in_trailing_closure);
                }
            }
            StatementKind::If(if_statement) => {
                self.expression(&if_statement.condition, context, in_trailing_closure);
                self.statement(&if_statement.then_branch, context, in_trailing_closure);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.statement(else_branch, context, in_trailing_closure);
                }
            }
            StatementKind::While(while_statement) => {
                self.expression(&while_statement.condition, context, in_trailing_closure);
                self.statement(&while_statement.body, context, in_trailing_closure);
            }
            StatementKind::DoWhile(do_while_statement) => {
                self.statement(&do_while_statement.body, context, in_trailing_closure);
                self.expression(&do_while_statement.condition, context, in_trailing_closure);
            }
            StatementKind::For(for_statement) => {
                self.static_paths
                    .push_for_scope(for_statement.initializer.as_ref());
                self.push_match_subject_scope();
                if let Some(initializer) = &for_statement.initializer {
                    match initializer {
                        ForInitializer::Variable(variable) => {
                            self.variable(variable, context, in_trailing_closure);
                        }
                        ForInitializer::Expression(expression) => {
                            self.expression(expression, context, in_trailing_closure);
                        }
                    }
                }
                if let Some(condition) = &for_statement.condition {
                    self.expression(condition, context, in_trailing_closure);
                }
                if let Some(update) = &for_statement.update {
                    self.expression(update, context, in_trailing_closure);
                }
                self.statement(&for_statement.body, context, in_trailing_closure);
                self.pop_match_subject_scope();
                self.static_paths.pop_scope();
            }
            StatementKind::ForIn(for_in_statement) => {
                self.static_paths
                    .push_iteration_scope(&for_in_statement.binding);
                self.push_match_subject_scope();
                self.for_each_binding(&for_in_statement.binding, context, in_trailing_closure);
                self.expression(&for_in_statement.expression, context, in_trailing_closure);
                self.statement(&for_in_statement.body, context, in_trailing_closure);
                self.pop_match_subject_scope();
                self.static_paths.pop_scope();
            }
            StatementKind::ForOf(for_of_statement) => {
                self.static_paths
                    .push_iteration_scope(&for_of_statement.binding);
                if for_of_statement.is_await && in_trailing_closure {
                    self.error(
                        for_of_statement.span,
                        "`for await` is not allowed in a trailing closure; use an explicit async arrow function",
                    );
                    self.static_paths.pop_scope();
                }
                self.push_match_subject_scope();
                self.for_each_binding(&for_of_statement.binding, context, in_trailing_closure);
                self.expression(&for_of_statement.expression, context, in_trailing_closure);
                self.statement(&for_of_statement.body, context, in_trailing_closure);
                self.pop_match_subject_scope();
            }
            StatementKind::Break(_) | StatementKind::Continue(_) => {}
            StatementKind::Try(try_statement) => {
                self.block(&try_statement.body, context, in_trailing_closure);
                for (index, clause) in try_statement.catch_clauses.iter().enumerate() {
                    self.static_paths
                        .push_catch_scope(clause.parameter.as_ref());
                    self.push_match_subject_scope();
                    if clause.parameter.is_none() && index + 1 != try_statement.catch_clauses.len()
                    {
                        self.error(
                            clause.span,
                            "a catch-all clause must be the last catch clause",
                        );
                    }
                    if let Some(parameter) = &clause.parameter {
                        if let Some(pattern) = &parameter.pattern {
                            self.pattern(pattern);
                        }
                        if let Some(type_node) = &parameter.type_node {
                            self.type_node(type_node);
                        }
                        if let Some(guard) = &parameter.guard {
                            self.expression(guard, context, in_trailing_closure);
                        }
                        let domain = parameter
                            .type_node
                            .as_ref()
                            .and_then(|type_node| self.match_subject_domain_for_type(type_node));
                        self.declare_match_name(parameter.name.name.clone(), domain);
                    }
                    self.block(&clause.body, context, in_trailing_closure);
                    self.static_paths.pop_scope();
                    self.pop_match_subject_scope();
                }
                if let Some(finally_body) = &try_statement.finally_body {
                    self.block(
                        finally_body,
                        YieldContext {
                            generator: context.generator,
                            match_target: context.match_target,
                            generator_finally: context.generator,
                        },
                        in_trailing_closure,
                    );
                }
            }
            StatementKind::Using(using_statement) => {
                if using_statement.is_await && in_trailing_closure {
                    self.error(
                        using_statement.span,
                        "`await using` is not allowed in a trailing closure; use an explicit async arrow function",
                    );
                }
                for declaration in &using_statement.declarations {
                    if let Some(type_node) = &declaration.type_node {
                        self.type_node(type_node);
                    }
                    self.expression(&declaration.initializer, context, in_trailing_closure);
                    let domain = declaration
                        .type_node
                        .as_ref()
                        .and_then(|type_node| self.match_subject_domain_for_type(type_node));
                    self.declare_match_name(declaration.name.name.clone(), domain);
                }
            }
            StatementKind::Block(block) => {
                self.block(block, context, in_trailing_closure);
            }
            StatementKind::Expression(expression_statement) => {
                self.expression(
                    &expression_statement.expression,
                    context,
                    in_trailing_closure,
                );
            }
        }
    }

    fn variable(
        &mut self,
        variable: &VariableStatement,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        for declaration in &variable.declarations {
            self.binding_pattern(&declaration.pattern, context, in_trailing_closure);
            if let Some(type_node) = &declaration.type_node {
                self.type_node(type_node);
            }
            if let Some(initializer) = &declaration.initializer {
                self.expression(initializer, context, in_trailing_closure);
            }
            self.declare_match_binding(&declaration.pattern, declaration.type_node.as_ref());
        }
    }

    fn for_each_binding(
        &mut self,
        binding: &ForEachBinding,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        match binding {
            ForEachBinding::Variable(variable) => {
                self.variable(variable, context, in_trailing_closure);
            }
            ForEachBinding::Expression(expression) => {
                if !is_valid_assignment_target(expression) {
                    self.error(expression.span, "invalid assignment target");
                }
                self.expression(expression, context, in_trailing_closure);
            }
        }
    }

    fn block(&mut self, block: &BlockStatement, context: YieldContext, in_trailing_closure: bool) {
        self.push_match_subject_scope();
        self.statements(&block.statements, context, in_trailing_closure);
        self.pop_match_subject_scope();
    }

    fn function_declaration(
        &mut self,
        function: &FunctionDeclaration,
        outer_context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.push_match_subject_scope();
        self.type_parameters(&function.type_parameters);
        self.static_paths
            .push_shadow_scope(Self::parameter_binding_names(&function.parameters));
        self.parameters(&function.parameters, outer_context, in_trailing_closure);
        if let Some(return_type) = &function.return_type {
            self.type_node(return_type);
        }
        self.statements(
            &function.body.statements,
            YieldContext {
                generator: function.is_generator,
                match_target: false,
                generator_finally: false,
            },
            false,
        );
        self.static_paths.pop_scope();
        self.pop_match_subject_scope();
    }

    fn function_expression(
        &mut self,
        function: &FunctionExpression,
        outer_context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.push_match_subject_scope();
        self.type_parameters(&function.type_parameters);
        self.static_paths
            .push_shadow_scope(Self::parameter_binding_names(&function.parameters));
        self.parameters(&function.parameters, outer_context, in_trailing_closure);
        if let Some(return_type) = &function.return_type {
            self.type_node(return_type);
        }
        self.statements(
            &function.body.statements,
            YieldContext {
                generator: true,
                match_target: false,
                generator_finally: false,
            },
            false,
        );
        self.static_paths.pop_scope();
        self.pop_match_subject_scope();
    }

    fn arrow(
        &mut self,
        arrow: &ArrowFunctionExpression,
        outer_context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.push_match_subject_scope();
        self.type_parameters(&arrow.type_parameters);
        for parameter in &arrow.parameters {
            for annotation in &parameter.annotations {
                self.error(
                    annotation.span,
                    "annotations are not allowed on arrow function parameters",
                );
            }
        }
        let body_in_trailing_closure = in_trailing_closure && !arrow.is_async;
        self.static_paths
            .push_shadow_scope(Self::parameter_binding_names(&arrow.parameters));
        self.parameters(&arrow.parameters, outer_context, body_in_trailing_closure);
        if let Some(return_type) = &arrow.return_type {
            self.type_node(return_type);
        }
        match &arrow.body {
            ArrowFunctionBody::Expression(expression) => {
                self.expression(
                    expression,
                    YieldContext::default(),
                    body_in_trailing_closure,
                );
            }
            ArrowFunctionBody::Block(block) => {
                self.block(block, YieldContext::default(), body_in_trailing_closure);
            }
        }
        self.static_paths.pop_scope();
        self.pop_match_subject_scope();
    }

    fn class(
        &mut self,
        class: &ClassDeclaration,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.class_parts(
            class.is_abstract,
            &class.type_parameters,
            class.extends.as_ref(),
            &class.implements,
            &class.members,
            context,
            in_trailing_closure,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn class_parts(
        &mut self,
        is_abstract_class: bool,
        type_parameters: &[TypeParameter],
        extends: Option<&ClassHeritage>,
        implements: &[TypeNode],
        members: &[ClassMember],
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.type_parameters(type_parameters);
        let mut accessor_access = HashMap::new();
        if let Some(extends) = extends {
            match extends {
                ClassHeritage::Type(type_node) => self.type_node(type_node),
                ClassHeritage::Expression(expression) => {
                    self.expression(expression, context, in_trailing_closure);
                }
            }
        }
        for interface in implements {
            self.type_node(interface);
        }

        for member in members {
            self.reject_transparent_annotations(&member.annotations, member.span);
            if let ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) =
                &member.kind
            {
                if let Some(name) = member_name_key(&accessor.name) {
                    let key = (accessor.modifiers.is_static, name);
                    let access = access_key(accessor.modifiers.access);
                    let getter = matches!(member.kind, ClassMemberKind::Getter(_));
                    let previous = accessor_access.entry(key).or_insert((getter, access));
                    if previous.0 != getter && previous.1 != access {
                        self.error_with_code(
                            accessor.name.span(),
                            "accessor-access-mismatch",
                            "getter and setter must have the same access modifier",
                        );
                    }
                }
            }
            let member_modifiers = match &member.kind {
                ClassMemberKind::Field(field) => Some(&field.modifiers),
                ClassMemberKind::Method(method) => Some(&method.modifiers),
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    Some(&accessor.modifiers)
                }
                ClassMemberKind::Constructor(constructor) => Some(&constructor.modifiers),
                ClassMemberKind::IndexSignature(_) | ClassMemberKind::StaticBlock(_) => None,
            };
            if member_modifiers.is_some_and(|modifiers| modifiers.is_override) && extends.is_none()
            {
                self.error(
                    member.span,
                    "`override` is only valid in a class with a base class",
                );
            }
            match &member.kind {
                ClassMemberKind::Field(field) => {
                    self.member_name(&field.name, in_trailing_closure);
                    if field.modifiers.is_abstract {
                        if !is_abstract_class {
                            self.error(
                                member.span,
                                "a non-abstract class cannot declare an abstract member",
                            );
                        }
                        if field.initializer.is_some() {
                            self.error(field.span, "an abstract field cannot have an initializer");
                        }
                        if field.modifiers.is_static {
                            self.error(member.span, "a static class member cannot be abstract");
                        }
                        if field.modifiers.access == Some(AccessModifier::Private) {
                            self.error(member.span, "an abstract class member cannot be private");
                        }
                    }
                    if let Some(type_node) = &field.type_node {
                        self.type_node(type_node);
                    }
                    if let Some(initializer) = &field.initializer {
                        self.expression(initializer, YieldContext::default(), in_trailing_closure);
                    }
                }
                ClassMemberKind::Method(method) => {
                    self.push_match_subject_scope();
                    self.member_name(&method.name, in_trailing_closure);
                    if method.modifiers.is_readonly {
                        self.error(
                            member.span,
                            "`readonly` is only valid on class fields and parameter properties",
                        );
                    }
                    if method.modifiers.is_abstract {
                        if !is_abstract_class {
                            self.error(
                                member.span,
                                "a non-abstract class cannot declare an abstract member",
                            );
                        }
                        if method.modifiers.is_static {
                            self.error(member.span, "a static class member cannot be abstract");
                        }
                        if !method.body.span.is_empty() {
                            self.error(method.body.span, "an abstract method cannot have a body");
                        }
                        if method.modifiers.access == Some(AccessModifier::Private) {
                            self.error(member.span, "an abstract class member cannot be private");
                        }
                        if method.is_async {
                            self.error(member.span, "an abstract method cannot be async");
                        }
                        if method.is_generator {
                            self.error(member.span, "an abstract method cannot be a generator");
                        }
                    }
                    self.type_parameters(&method.type_parameters);
                    self.static_paths
                        .push_shadow_scope(Self::parameter_binding_names(&method.parameters));
                    self.parameters(&method.parameters, context, in_trailing_closure);
                    if let Some(return_type) = &method.return_type {
                        self.type_node(return_type);
                    }
                    self.statements(
                        &method.body.statements,
                        YieldContext {
                            generator: method.is_generator,
                            match_target: false,
                            generator_finally: false,
                        },
                        false,
                    );
                    self.static_paths.pop_scope();
                    self.pop_match_subject_scope();
                }
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    self.push_match_subject_scope();
                    self.member_name(&accessor.name, in_trailing_closure);
                    if accessor.is_async {
                        self.error(member.span, "class accessors cannot be async");
                    }
                    if accessor.modifiers.is_readonly {
                        self.error(
                            member.span,
                            "`readonly` is only valid on class fields and parameter properties",
                        );
                    }
                    if accessor.modifiers.is_abstract {
                        if !is_abstract_class {
                            self.error(
                                member.span,
                                "a non-abstract class cannot declare an abstract member",
                            );
                        }
                        if accessor.modifiers.is_static {
                            self.error(member.span, "a static class member cannot be abstract");
                        }
                        if accessor.body.is_some() {
                            self.error(member.span, "an abstract accessor cannot have a body");
                        }
                        if accessor.modifiers.access == Some(AccessModifier::Private) {
                            self.error(member.span, "an abstract class member cannot be private");
                        }
                    }
                    if matches!(member.kind, ClassMemberKind::Getter(_)) {
                        if !accessor.parameters.is_empty() {
                            self.error(member.span, "a getter cannot declare parameters");
                        }
                    } else {
                        if accessor.parameters.len() != 1 {
                            self.error(member.span, "a setter must declare exactly one parameter");
                        } else {
                            let parameter = &accessor.parameters[0];
                            if parameter.is_rest
                                || parameter.optional
                                || parameter.default_value.is_some()
                            {
                                self.error(
                                    parameter.span,
                                    "a setter parameter cannot be optional, rest, or have a default value",
                                );
                            }
                        }
                        if accessor.return_type.is_some() {
                            self.error(member.span, "a setter cannot declare a return type");
                        }
                    }
                    self.static_paths
                        .push_shadow_scope(Self::parameter_binding_names(&accessor.parameters));
                    self.parameters(&accessor.parameters, context, in_trailing_closure);
                    if let Some(return_type) = &accessor.return_type {
                        self.type_node(return_type);
                    }
                    if let Some(body) = &accessor.body {
                        self.statements(&body.statements, YieldContext::default(), false);
                    }
                    self.static_paths.pop_scope();
                    self.pop_match_subject_scope();
                }
                ClassMemberKind::Constructor(constructor) => {
                    self.push_match_subject_scope();
                    if constructor.modifiers.is_readonly {
                        self.error(member.span, "a constructor cannot be readonly");
                    }
                    self.type_parameters(&constructor.type_parameters);
                    self.static_paths
                        .push_shadow_scope(Self::parameter_binding_names(&constructor.parameters));
                    self.parameters(&constructor.parameters, context, in_trailing_closure);
                    self.statements(&constructor.body.statements, YieldContext::default(), false);
                    self.static_paths.pop_scope();
                    self.pop_match_subject_scope();
                }
                ClassMemberKind::IndexSignature(signature) => {
                    self.type_node(&signature.parameter_type);
                    self.type_node(&signature.type_node);
                }
                ClassMemberKind::StaticBlock(block) => {
                    self.push_match_subject_scope();
                    self.statements(&block.body.statements, YieldContext::default(), false);
                    self.pop_match_subject_scope();
                }
            }
        }
    }

    fn interface(
        &mut self,
        interface: &InterfaceDeclaration,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.interface_depth += 1;
        for parameter in &interface.type_parameters {
            if let Some(constraint) = &parameter.constraint {
                self.type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.type_node(default);
            }
        }
        for parent in &interface.extends {
            self.type_node(parent);
        }

        let transparent = self.annotations_contain_transparent(&interface.annotations);
        if transparent && (!interface.members.is_empty() || interface.type_computation.is_some()) {
            self.error(
                interface.span,
                "a `@Transparent` interface must have an empty body",
            );
        }

        let has_type_computation = interface.type_computation.is_some();
        let has_call = interface
            .members
            .iter()
            .any(|member| matches!(member.kind, InterfaceMemberKind::CallSignature(_)));
        let has_construct = interface
            .members
            .iter()
            .any(|member| matches!(member.kind, InterfaceMemberKind::ConstructSignature(_)));
        let has_return = interface
            .members
            .iter()
            .any(|member| matches!(member.kind, InterfaceMemberKind::Return(_)))
            || interface
                .type_computation
                .as_ref()
                .is_some_and(type_computation_contains_return);
        let has_type_alias = interface
            .members
            .iter()
            .any(|member| matches!(member.kind, InterfaceMemberKind::TypeAlias(_)))
            || interface
                .type_computation
                .as_ref()
                .is_some_and(type_computation_contains_type_alias);

        if has_type_computation && !interface.extends.is_empty() {
            self.error(
                interface.span,
                "type calculation interfaces cannot extend other interfaces",
            );
        }

        if has_type_alias && !has_return {
            self.error_with_code(
                interface.span,
                "type-computation-return",
                "local `type` aliases are only allowed in type calculation interfaces with a `return` member",
            );
        } else if has_type_computation
            && interface.members.iter().any(|member| {
                !matches!(
                    member.kind,
                    InterfaceMemberKind::Return(_) | InterfaceMemberKind::TypeAlias(_)
                )
            })
        {
            self.error(
                interface.span,
                "type calculation interfaces may only contain local `type` aliases and `return <Type>` members",
            );
        } else if has_call && has_construct {
            self.error(
                interface.span,
                "function signature and constructor signature interfaces cannot be mixed",
            );
        } else if has_call
            && interface
                .members
                .iter()
                .any(|member| !matches!(member.kind, InterfaceMemberKind::CallSignature(_)))
        {
            self.error(
                interface.span,
                "function signature interfaces may only contain call signatures",
            );
        } else if has_construct {
            for member in &interface.members {
                if matches!(member.kind, InterfaceMemberKind::CallSignature(_)) {
                    self.error(
                        member.span,
                        "function signature and constructor signature interfaces cannot be mixed",
                    );
                }
                if matches!(member.kind, InterfaceMemberKind::IndexSignature(_)) {
                    self.error_with_code(
                        member.span,
                        "construct-signature-member",
                        "constructor signature interfaces may only declare named static-side member contracts",
                    );
                }
                if let InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) = &member.kind
                {
                    if method.body.is_some() {
                        self.error(
                            member.span,
                            "constructor signature interfaces may only declare static-side member contracts",
                        );
                    }
                }
            }
        }

        if let Some(type_computation) = &interface.type_computation {
            let flow = self.validate_type_computation_block(type_computation);
            if flow == TypeComputationFlow::FallsThrough && (has_return || !has_type_alias) {
                self.error_with_code(
                    interface.span,
                    "type-computation-return",
                    "type calculation interface must return a type on all normal paths",
                );
            }
        }

        for member in &interface.members {
            self.reject_transparent_annotations(&member.annotations, member.span);
            match &member.kind {
                InterfaceMemberKind::Field(field) => {
                    self.member_name(&field.name, in_trailing_closure);
                    self.type_node(&field.type_node);
                }
                InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) => {
                    self.member_name(&method.name, in_trailing_closure);
                    if matches!(member.kind, InterfaceMemberKind::Getter(_)) {
                        if !method.parameters.is_empty() {
                            self.error(
                                member.span,
                                "an interface getter cannot declare parameters",
                            );
                        }
                    } else if matches!(member.kind, InterfaceMemberKind::Setter(_)) {
                        if method.parameters.len() != 1 {
                            self.error(
                                member.span,
                                "an interface setter must declare exactly one parameter",
                            );
                        } else {
                            let parameter = &method.parameters[0];
                            if parameter.is_rest
                                || parameter.optional
                                || parameter.default_value.is_some()
                            {
                                self.error(
                                    parameter.span,
                                    "an interface setter parameter cannot be optional, rest, or have a default value",
                                );
                            }
                        }
                        if method.return_type.is_some() {
                            self.error(
                                member.span,
                                "an interface setter cannot declare a return type",
                            );
                        }
                    }
                    self.type_parameters(&method.type_parameters);
                    for parameter in &method.parameters {
                        if let Some(type_node) = &parameter.type_node {
                            self.type_node(type_node);
                        }
                    }
                    if let Some(return_type) = &method.return_type {
                        self.type_node(return_type);
                    }
                    if let Some(body) = &method.body {
                        self.statements(
                            &body.statements,
                            YieldContext {
                                generator: method.is_generator,
                                match_target: false,
                                generator_finally: false,
                            },
                            false,
                        );
                    }
                }
                InterfaceMemberKind::CallSignature(signature)
                | InterfaceMemberKind::ConstructSignature(signature) => {
                    self.type_parameters(&signature.type_parameters);
                    for parameter in &signature.parameters {
                        if let Some(type_node) = &parameter.type_node {
                            self.type_node(type_node);
                        }
                    }
                    self.type_node(&signature.return_type);
                }
                InterfaceMemberKind::Return(return_type) => {
                    if !has_type_computation {
                        self.type_node(&return_type.type_node);
                    }
                }
                InterfaceMemberKind::TypeAlias(type_alias) => {
                    if !has_type_computation {
                        self.type_parameters(&type_alias.type_parameters);
                        self.type_node(&type_alias.type_node);
                    }
                }
                InterfaceMemberKind::IndexSignature(signature) => {
                    self.type_node(&signature.parameter_type);
                    self.type_node(&signature.type_node);
                }
            }
        }

        let _ = (context, in_trailing_closure);
        self.interface_depth -= 1;
    }

    fn validate_type_computation_block(
        &mut self,
        block: &TypeComputationBlock,
    ) -> TypeComputationFlow {
        let mut returns = false;
        let mut saw_terminating_return = false;
        let mut terminated_with_return_never = false;
        let mut reported_unreachable = false;

        for statement in &block.statements {
            if saw_terminating_return && !reported_unreachable {
                let message = if terminated_with_return_never {
                    "unreachable statement after `return never` in a type computation block"
                } else {
                    "unreachable statement after `return` in a type computation block"
                };
                self.error_with_code(statement.span(), "unreachable-type-computation", message);
                reported_unreachable = true;
            }

            let flow = self.validate_type_computation_statement(statement);
            if flow == TypeComputationFlow::Returns {
                returns = true;
                saw_terminating_return = true;
                terminated_with_return_never = matches!(
                    statement,
                    TypeComputationStatement::Return(return_type)
                        if type_node_is_never(&return_type.type_node)
                );
            }
        }

        if returns {
            TypeComputationFlow::Returns
        } else {
            TypeComputationFlow::FallsThrough
        }
    }

    fn type_computation_condition(&mut self, condition: &TypeNode) {
        if !is_type_computation_condition(condition) {
            self.error_with_code(
                condition.span,
                "type-computation-condition",
                "type computation conditions must be a boolean literal, `instanceof`, or `==` comparison",
            );
        }
        self.type_node(condition);
    }

    fn validate_type_computation_statement(
        &mut self,
        statement: &TypeComputationStatement,
    ) -> TypeComputationFlow {
        match statement {
            TypeComputationStatement::TypeAlias(type_alias) => {
                self.type_parameters(&type_alias.type_parameters);
                self.type_node(&type_alias.type_node);
                TypeComputationFlow::FallsThrough
            }
            TypeComputationStatement::Return(return_type) => {
                self.type_node(&return_type.type_node);
                TypeComputationFlow::Returns
            }
            TypeComputationStatement::If(if_statement) => {
                self.type_computation_condition(&if_statement.condition);
                let then_flow = self.validate_type_computation_block(&if_statement.then_branch);
                let else_flow = if_statement
                    .else_branch
                    .as_ref()
                    .map_or(TypeComputationFlow::FallsThrough, |else_branch| {
                        self.validate_type_computation_statement(else_branch)
                    });
                if then_flow == TypeComputationFlow::Returns
                    && else_flow == TypeComputationFlow::Returns
                {
                    TypeComputationFlow::Returns
                } else {
                    TypeComputationFlow::FallsThrough
                }
            }
            TypeComputationStatement::Block(block) => self.validate_type_computation_block(block),
        }
    }

    fn type_parameters(&mut self, parameters: &[TypeParameter]) {
        for parameter in parameters {
            if let Some(constraint) = &parameter.constraint {
                self.type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.type_node(default);
            }
        }
    }

    fn member_name(&mut self, name: &MemberName, in_trailing_closure: bool) {
        if let MemberName::Computed(expression) = name {
            self.expression(expression, YieldContext::default(), in_trailing_closure);
        }
    }

    fn parameters(
        &mut self,
        parameters: &[Parameter],
        _context: YieldContext,
        in_trailing_closure: bool,
    ) {
        for parameter in parameters {
            self.reject_transparent_annotations(&parameter.annotations, parameter.span);
            self.binding_pattern(
                &parameter.pattern,
                YieldContext::default(),
                in_trailing_closure,
            );
            if let Some(type_node) = &parameter.type_node {
                self.type_node(type_node);
            }
            if let Some(default_value) = &parameter.default_value {
                self.expression(default_value, YieldContext::default(), in_trailing_closure);
            }
            let type_node = if parameter.optional || parameter.is_rest {
                None
            } else {
                parameter.type_node.as_ref()
            };
            self.declare_match_binding(&parameter.pattern, type_node);
        }
    }

    fn binding_pattern(
        &mut self,
        pattern: &BindingPattern,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        let BindingPattern::Array(array) = pattern else {
            return;
        };
        for element in &array.elements {
            match element {
                ArrayBindingElement::Binding {
                    pattern,
                    default_value,
                    ..
                } => {
                    self.binding_pattern(pattern, context, in_trailing_closure);
                    if let Some(default_value) = default_value {
                        self.expression(default_value, context, in_trailing_closure);
                    }
                }
                ArrayBindingElement::Hole(_) => {}
                ArrayBindingElement::Rest(rest) => {
                    self.binding_pattern(&rest.pattern, context, in_trailing_closure);
                }
            }
        }
    }

    fn pattern(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Type { type_node, .. } => self.type_node(type_node),
            PatternKind::Or(alternatives) => {
                let mut expected = None;
                for alternative in alternatives {
                    self.pattern(alternative);
                    let mut bindings = Vec::new();
                    pattern_bindings(alternative, &mut bindings);
                    let mut names = HashSet::new();
                    for binding in &bindings {
                        if !names.insert(binding.name.clone()) {
                            self.error(
                                binding.span,
                                format!(
                                    "binding `{}` is repeated within one pattern alternative",
                                    binding.name
                                ),
                            );
                        }
                    }
                    if let Some(expected) = &expected {
                        if names != *expected {
                            self.error(
                                alternative.span,
                                "all `||` pattern alternatives must bind the same variable names",
                            );
                        }
                    } else {
                        expected = Some(names);
                    }
                }
            }
            PatternKind::Array(array) => {
                for element in &array.elements {
                    self.pattern(element);
                }
                self.reject_duplicate_pattern_bindings(&array.elements);
            }
            PatternKind::Enum { payload, .. } => {
                if let Some(payload) = payload {
                    for element in payload {
                        self.pattern(element);
                    }
                    self.reject_duplicate_pattern_bindings(payload);
                }
            }
            PatternKind::Rest(inner) => {
                self.pattern(inner);
            }
            PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Binding(_)
            | PatternKind::Literal(_)
            | PatternKind::SpecialConstant(_) => {}
        }
    }

    fn reject_duplicate_pattern_bindings(&mut self, patterns: &[Pattern]) {
        let mut bindings = Vec::new();
        for pattern in patterns {
            pattern_bindings(pattern, &mut bindings);
        }
        let mut names = HashSet::new();
        for binding in bindings {
            if !names.insert(binding.name.clone()) {
                self.error(
                    binding.span,
                    format!(
                        "binding `{}` is repeated within one pattern alternative",
                        binding.name
                    ),
                );
            }
        }
    }

    fn expression(
        &mut self,
        expression: &Expression,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        match &expression.kind {
            ExpressionKind::Identifier(_)
            | ExpressionKind::NumberLiteral(_)
            | ExpressionKind::BigIntLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral
            | ExpressionKind::This
            | ExpressionKind::Super => {}
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            self.expression(expression, context, in_trailing_closure);
                        }
                        ArrayElement::Spread(spread) => {
                            self.expression(&spread.argument, context, in_trailing_closure);
                        }
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner) => {
                self.expression(inner, context, in_trailing_closure);
            }
            ExpressionKind::Unary { operand, .. } => {
                self.expression(operand, context, in_trailing_closure);
            }
            ExpressionKind::Update { operand, .. } => {
                if !is_valid_update_target(operand) {
                    self.error(operand.span, "invalid update target");
                }
                self.expression(operand, context, in_trailing_closure);
            }
            ExpressionKind::Binary { left, right, .. } => {
                self.expression(left, context, in_trailing_closure);
                self.expression(right, context, in_trailing_closure);
            }
            ExpressionKind::InstanceOf { value, type_node } => {
                self.expression(value, context, in_trailing_closure);
                self.type_node(type_node);
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.expression(condition, context, in_trailing_closure);
                self.expression(when_true, context, in_trailing_closure);
                self.expression(when_false, context, in_trailing_closure);
            }
            ExpressionKind::Assignment {
                target,
                operator,
                value,
            } => {
                if !is_valid_assignment_target(target) {
                    self.error(target.span, "invalid assignment target");
                }
                if *operator != AssignmentOperator::Assign
                    && matches!(target.kind, ExpressionKind::ArrayLiteral(_))
                {
                    self.error(
                        target.span,
                        "destructuring assignment only supports the `=` operator",
                    );
                }
                self.expression(target, context, in_trailing_closure);
                self.expression(value, context, in_trailing_closure);
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                optional: _,
            } => {
                if !self.in_macro
                    && self
                        .semantics
                        .macro_context_binding(callee)
                        .is_some_and(|binding| {
                            !self
                                .match_subject_scopes
                                .iter()
                                .any(|scope| scope.contains_key(binding))
                        })
                {
                    self.error_with_code(
                        expression.span,
                        "invalid-macro-context",
                        "`useMacroContext()` is only available during macro expansion",
                    );
                }
                self.expression(callee, context, in_trailing_closure);
                for type_argument in type_arguments {
                    self.type_node(type_argument);
                }
                self.call_arguments(arguments, context, in_trailing_closure);
                if let Some(closure) = trailing_closure {
                    self.arrow(closure, context, true);
                }
            }
            ExpressionKind::Member { object, .. } => {
                self.expression(object, context, in_trailing_closure);
            }
            ExpressionKind::Index {
                object,
                index,
                optional: _,
            } => {
                self.expression(object, context, in_trailing_closure);
                self.expression(index, context, in_trailing_closure);
                self.module_expression_strings
                    .record(index, self.static_paths.property_key(index));
            }
            ExpressionKind::New {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
            } => {
                self.expression(callee, context, in_trailing_closure);
                for type_argument in type_arguments {
                    self.type_node(type_argument);
                }
                self.call_arguments(arguments, context, in_trailing_closure);
                if let Some(closure) = trailing_closure {
                    self.arrow(closure, context, true);
                }
            }
            ExpressionKind::Await(inner) => {
                if in_trailing_closure {
                    self.error(
                        expression.span,
                        "`await` is not allowed in a trailing closure; use an explicit async arrow function",
                    );
                }
                self.expression(inner, context, in_trailing_closure);
            }
            ExpressionKind::Yield(yield_expression) => {
                if yield_expression.delegate && yield_expression.argument.is_none() {
                    self.error(
                        yield_expression.span,
                        "`yield*` requires a delegation operand",
                    );
                }
                if context.generator_finally && !context.match_target {
                    self.error(
                        yield_expression.span,
                        "a generator cannot yield from a `finally` block",
                    );
                }
                if yield_expression.delegate {
                    if context.match_target {
                        self.error(
                            yield_expression.span,
                            "`yield*` is not allowed in a match branch",
                        );
                    } else if !context.generator {
                        self.error(
                            yield_expression.span,
                            "`yield*` is only allowed inside a generator function",
                        );
                    }
                } else if !context.match_target && !context.generator {
                    self.error(
                        yield_expression.span,
                        "`yield` is only allowed in a generator function or match branch",
                    );
                }
                if let Some(argument) = &yield_expression.argument {
                    self.expression(argument, context, in_trailing_closure);
                }
            }
            ExpressionKind::Arrow(arrow) => {
                self.arrow(arrow, context, false);
            }
            ExpressionKind::Function(function) => {
                self.function_expression(function, context, in_trailing_closure);
            }
            ExpressionKind::Class(class) => {
                self.class_parts(
                    class.is_abstract,
                    &class.type_parameters,
                    class.extends.as_ref(),
                    &class.implements,
                    &class.members,
                    context,
                    in_trailing_closure,
                );
            }
            ExpressionKind::Import(import) => {
                if let Some(path) = self.static_paths.resolve(&import.argument) {
                    if !matches!(import.argument.kind, ExpressionKind::StringLiteral(_)) {
                        self.module_expression_strings
                            .computed_imports
                            .push(import.argument.span);
                    }
                    self.module_expression_strings
                        .record(&import.argument, Some(path));
                } else {
                    self.error(
                        import.argument.span,
                        "dynamic import requires a compile-time determinable module path",
                    );
                }
                self.expression(&import.argument, context, in_trailing_closure);
            }
            ExpressionKind::As {
                expression: inner,
                type_node,
            } => {
                self.expression(inner, context, in_trailing_closure);
                self.type_node(type_node);
            }
            ExpressionKind::Match(match_expression) => {
                let subject_domain =
                    self.match_subject_domain_for_expression(&match_expression.subject);
                self.expression(&match_expression.subject, context, in_trailing_closure);
                self.check_match_reachability(match_expression, subject_domain.as_ref());
                for arm in &match_expression.arms {
                    self.pattern(&arm.pattern);
                    let arm_context = YieldContext {
                        generator: context.generator,
                        match_target: true,
                        generator_finally: context.generator_finally,
                    };
                    self.push_match_subject_scope();
                    let mut bindings = Vec::new();
                    pattern_bindings(&arm.pattern, &mut bindings);
                    let shadow_names = bindings
                        .iter()
                        .map(|binding| binding.name.clone())
                        .collect::<Vec<_>>();
                    for binding in bindings {
                        self.declare_match_name(binding.name.clone(), None);
                    }
                    self.static_paths.push_shadow_scope(shadow_names);
                    if let Some(guard) = &arm.guard {
                        self.expression(guard, arm_context, in_trailing_closure);
                    }
                    match &arm.body {
                        MatchArmBody::Expression(expression) => {
                            self.expression(expression, arm_context, in_trailing_closure);
                        }
                        MatchArmBody::Block(block) => {
                            self.block(block, arm_context, in_trailing_closure);
                        }
                    }
                    self.static_paths.pop_scope();
                    self.pop_match_subject_scope();
                }
            }
            ExpressionKind::Template(template) => {
                for embedded in &template.expressions {
                    self.expression(embedded, context, in_trailing_closure);
                }
            }
            ExpressionKind::Quote(quote) => {
                for item in &quote.body.items {
                    if let QuoteItem::Interpolation(interpolation) = item {
                        self.expression(&interpolation.expression, context, in_trailing_closure);
                    }
                }
            }
            ExpressionKind::Annotation(annotation) => {
                if self.annotation_value_depth == 0 {
                    self.error(
                        expression.span,
                        "annotations are not expressions; use `@` only in declaration positions or nested annotation arguments",
                    );
                } else {
                    self.annotation_arguments(annotation, context, in_trailing_closure);
                }
            }
        }
    }

    fn call_arguments(
        &mut self,
        arguments: &[CallArgument],
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        for argument in arguments {
            match argument {
                CallArgument::Expression(expression) => {
                    self.expression(expression, context, in_trailing_closure);
                }
                CallArgument::Spread(spread) => {
                    self.expression(&spread.argument, context, in_trailing_closure);
                }
            }
        }
    }

    fn annotation_arguments(
        &mut self,
        annotation: &Annotation,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.annotation_value_depth += 1;
        for argument in &annotation.arguments {
            match argument {
                AnnotationArgument::Expression(expression) => {
                    self.expression(expression, context, in_trailing_closure);
                }
                AnnotationArgument::Type(type_node) => {
                    self.type_node(type_node);
                }
                AnnotationArgument::Spread(spread) => {
                    self.expression(&spread.argument, context, in_trailing_closure);
                }
            }
        }
        self.annotation_value_depth -= 1;
    }

    fn type_node(&mut self, type_node: &TypeNode) {
        if self.interface_depth > 0 && matches!(type_node.kind, TypeNodeKind::Function(_)) {
            self.error(
                type_node.span,
                "interface declarations cannot use inline arrow function types; refer to a named function interface",
            );
        }

        match &type_node.kind {
            TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
                for argument in arguments {
                    self.type_node(argument);
                }
            }
            TypeNodeKind::Infer { constraint, .. } => {
                if self.infer_allowed == 0 {
                    self.error(
                        type_node.span,
                        "`infer` is only valid in conditional `extends` clauses and type-match patterns",
                    );
                }
                if let Some(constraint) = constraint {
                    self.type_node(constraint);
                }
            }
            TypeNodeKind::Wildcard => {
                if self.wildcard_allowed == 0 {
                    self.error(
                        type_node.span,
                        "the wildcard type is only valid in type-match patterns",
                    );
                }
            }
            TypeNodeKind::Literal(_) | TypeNodeKind::TypeQuery(_) => {}
            TypeNodeKind::Array(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => self.type_node(inner),
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => {
                self.type_node(object_type);
                self.type_node(index_type);
            }
            TypeNodeKind::Readonly(inner) => {
                if !is_readonly_type_operand(inner) {
                    self.error(
                        type_node.span,
                        "`readonly` is only valid on array and tuple types",
                    );
                }
                self.type_node(inner);
            }
            TypeNodeKind::Tuple(elements) => {
                for element in elements {
                    self.type_node(element);
                }
            }
            TypeNodeKind::NamedTupleElement { type_node, .. } => self.type_node(type_node),
            TypeNodeKind::Function(function) => {
                self.type_parameters(&function.type_parameters);
                for parameter in &function.parameters {
                    self.type_node(&parameter.type_node);
                }
                self.type_node(&function.type_node);
            }
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => {
                self.type_node(check_type);
                self.infer_allowed += 1;
                self.type_node(extends_type);
                self.infer_allowed -= 1;
                self.type_node(true_type);
                self.type_node(false_type);
            }
            TypeNodeKind::Comparison { left, right, .. } => {
                self.type_node(left);
                self.type_node(right);
            }
            TypeNodeKind::Object(object) => {
                for member in &object.members {
                    match &member.kind {
                        TypeMemberKind::Property(property) => {
                            self.type_node(&property.type_node);
                        }
                        TypeMemberKind::Method(method) => {
                            self.type_parameters(&method.type_parameters);
                            for parameter in &method.parameters {
                                self.type_node(&parameter.type_node);
                            }
                            if let Some(return_type) = &method.return_type {
                                self.type_node(return_type);
                            }
                        }
                        TypeMemberKind::Getter(method) => {
                            if !method.parameters.is_empty() {
                                self.error(method.span, "a getter cannot declare parameters");
                            }
                            for parameter in &method.parameters {
                                self.type_node(&parameter.type_node);
                            }
                            if let Some(return_type) = &method.return_type {
                                self.type_node(return_type);
                            }
                        }
                        TypeMemberKind::Setter(method) => {
                            if method.parameters.len() != 1 {
                                self.error(
                                    method.span,
                                    "a setter must declare exactly one parameter",
                                );
                            } else {
                                let parameter = &method.parameters[0];
                                if parameter.is_rest || parameter.optional {
                                    self.error(
                                        parameter.span,
                                        "a setter parameter cannot be optional or rest",
                                    );
                                }
                            }
                            if method.return_type.is_some() {
                                self.error(method.span, "a setter cannot declare a return type");
                            }
                            for parameter in &method.parameters {
                                self.type_node(&parameter.type_node);
                            }
                            if let Some(return_type) = &method.return_type {
                                self.type_node(return_type);
                            }
                        }
                        TypeMemberKind::CallSignature(signature)
                        | TypeMemberKind::ConstructSignature(signature) => {
                            self.type_parameters(&signature.type_parameters);
                            for parameter in &signature.parameters {
                                self.type_node(&parameter.type_node);
                            }
                            self.type_node(&signature.type_node);
                        }
                        TypeMemberKind::IndexSignature(signature) => {
                            self.type_node(&signature.parameter_type);
                            self.type_node(&signature.type_node);
                        }
                    }
                }
            }
            TypeNodeKind::Mapped(mapped) => {
                self.type_node(&mapped.constraint);
                if let Some(name_type) = &mapped.name_type {
                    self.type_node(name_type);
                }
                self.type_node(&mapped.value_type);
            }
            TypeNodeKind::TemplateLiteral(template) => {
                for type_node in &template.types {
                    self.type_node(type_node);
                }
            }
            TypeNodeKind::Match(match_expression) => {
                self.type_node(&match_expression.subject);
                self.check_type_match_reachability(match_expression);
                for arm in &match_expression.arms {
                    if let Some(span) = first_inline_function_type(&arm.pattern)
                        .or_else(|| first_anonymous_callable_signature(&arm.pattern))
                    {
                        self.error(
                            span,
                            "type match patterns must refer to a named function interface instead of an inline arrow function type",
                        );
                    }
                    self.infer_allowed += 1;
                    self.wildcard_allowed += 1;
                    self.type_node(&arm.pattern);
                    self.wildcard_allowed -= 1;
                    self.infer_allowed -= 1;
                    if let Some(guard) = &arm.guard {
                        self.type_computation_condition(guard);
                    }
                    match &arm.body {
                        TypeMatchArmBody::Type(type_node) => self.type_node(type_node),
                        TypeMatchArmBody::Block(block) => {
                            let mut terminated_with_yield = false;
                            let mut reported_unreachable = false;
                            for (index, statement) in block.statements.iter().enumerate() {
                                let statement_span = match statement {
                                    TypeMatchBlockStatement::Yield { span, .. }
                                    | TypeMatchBlockStatement::Return { span, .. }
                                    | TypeMatchBlockStatement::Expression { span, .. } => *span,
                                };
                                if terminated_with_yield && !reported_unreachable {
                                    self.error_with_code(
                                        statement_span,
                                        "unreachable-type-computation",
                                        "unreachable statement after `yield` in a type match block",
                                    );
                                    reported_unreachable = true;
                                }
                                match statement {
                                    TypeMatchBlockStatement::Yield { type_node, .. }
                                    | TypeMatchBlockStatement::Return { type_node, .. } => {
                                        self.type_node(type_node);
                                        terminated_with_yield = true;
                                    }
                                    TypeMatchBlockStatement::Expression {
                                        span,
                                        type_node,
                                        has_semicolon,
                                    } => {
                                        if !has_semicolon && index + 1 != block.statements.len() {
                                            self.error(
                                                *span,
                                                "a type match block expression without a semicolon must be the final statement",
                                            );
                                        }
                                        self.type_node(type_node);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn reject_transparent_annotations(&mut self, annotations: &[Annotation], span: Span) {
        if self.annotations_contain_transparent(annotations) {
            self.error(
                span,
                "`@Transparent` is only allowed on interface declarations or enum declarations",
            );
        }
    }

    fn annotations_contain_transparent(&self, annotations: &[Annotation]) -> bool {
        has_transparent_annotation(annotations, &self.semantics)
    }

    fn transparent_annotation_span(&self, statement: &Statement) -> Option<Span> {
        let annotations = match &statement.kind {
            StatementKind::Import(import) => &import.annotations,
            StatementKind::Function(function) => &function.annotations,
            StatementKind::Class(class) => &class.annotations,
            StatementKind::Enum(enum_declaration) => &enum_declaration.annotations,
            StatementKind::Interface(_) => return None,
            StatementKind::TypeAlias(type_alias) => &type_alias.annotations,
            StatementKind::Namespace(namespace) => &namespace.annotations,
            StatementKind::Annotation(annotation) => &annotation.annotations,
            StatementKind::Macro(macro_declaration) => &macro_declaration.annotations,
            _ => return None,
        };

        if self.annotations_contain_transparent(annotations) {
            Some(statement.span)
        } else {
            None
        }
    }
}

fn first_inline_function_type(type_node: &TypeNode) -> Option<Span> {
    match &type_node.kind {
        TypeNodeKind::Function(_) => Some(type_node.span),
        TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
            arguments.iter().find_map(first_inline_function_type)
        }
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::Parenthesized(inner) => first_inline_function_type(inner),
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => first_inline_function_type(object_type)
            .or_else(|| first_inline_function_type(index_type)),
        TypeNodeKind::Tuple(elements) => elements.iter().find_map(first_inline_function_type),
        TypeNodeKind::NamedTupleElement { type_node, .. } => first_inline_function_type(type_node),
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => first_inline_function_type(check_type)
            .or_else(|| first_inline_function_type(extends_type))
            .or_else(|| first_inline_function_type(true_type))
            .or_else(|| first_inline_function_type(false_type)),
        TypeNodeKind::Comparison { left, right, .. } => {
            first_inline_function_type(left).or_else(|| first_inline_function_type(right))
        }
        TypeNodeKind::Object(object) => {
            object.members.iter().find_map(|member| match &member.kind {
                TypeMemberKind::Property(property) => {
                    first_inline_function_type(&property.type_node)
                }
                TypeMemberKind::Method(method)
                | TypeMemberKind::Getter(method)
                | TypeMemberKind::Setter(method) => method
                    .parameters
                    .iter()
                    .find_map(|parameter| first_inline_function_type(&parameter.type_node))
                    .or_else(|| {
                        method
                            .return_type
                            .as_ref()
                            .and_then(first_inline_function_type)
                    }),
                TypeMemberKind::CallSignature(signature)
                | TypeMemberKind::ConstructSignature(signature) => signature
                    .parameters
                    .iter()
                    .find_map(|parameter| first_inline_function_type(&parameter.type_node))
                    .or_else(|| first_inline_function_type(&signature.type_node)),
                TypeMemberKind::IndexSignature(signature) => {
                    first_inline_function_type(&signature.parameter_type)
                        .or_else(|| first_inline_function_type(&signature.type_node))
                }
            })
        }
        TypeNodeKind::Mapped(mapped) => first_inline_function_type(&mapped.constraint)
            .or_else(|| {
                mapped
                    .name_type
                    .as_deref()
                    .and_then(first_inline_function_type)
            })
            .or_else(|| first_inline_function_type(&mapped.value_type)),
        TypeNodeKind::TemplateLiteral(template) => {
            template.types.iter().find_map(first_inline_function_type)
        }
        TypeNodeKind::Match(match_expression) => {
            first_inline_function_type(&match_expression.subject).or_else(|| {
                match_expression.arms.iter().find_map(|arm| {
                    first_inline_function_type(&arm.pattern)
                        .or_else(|| arm.guard.as_ref().and_then(first_inline_function_type))
                        .or_else(|| match &arm.body {
                            TypeMatchArmBody::Type(type_node) => {
                                first_inline_function_type(type_node)
                            }
                            TypeMatchArmBody::Block(block) => {
                                block
                                    .statements
                                    .iter()
                                    .find_map(|statement| match statement {
                                        TypeMatchBlockStatement::Yield { type_node, .. }
                                        | TypeMatchBlockStatement::Return { type_node, .. } => {
                                            first_inline_function_type(type_node)
                                        }
                                        TypeMatchBlockStatement::Expression {
                                            type_node, ..
                                        } => first_inline_function_type(type_node),
                                    })
                            }
                        })
                })
            })
        }
        TypeNodeKind::Infer { .. }
        | TypeNodeKind::Wildcard
        | TypeNodeKind::Literal(_)
        | TypeNodeKind::TypeQuery(_) => None,
    }
}

fn first_anonymous_callable_signature(type_node: &TypeNode) -> Option<Span> {
    match &type_node.kind {
        TypeNodeKind::Object(object) => {
            object.members.iter().find_map(|member| match &member.kind {
                TypeMemberKind::CallSignature(_) | TypeMemberKind::ConstructSignature(_) => {
                    Some(member.span)
                }
                _ => None,
            })
        }
        TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
            arguments
                .iter()
                .find_map(first_anonymous_callable_signature)
        }
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::Parenthesized(inner) => first_anonymous_callable_signature(inner),
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => first_anonymous_callable_signature(object_type)
            .or_else(|| first_anonymous_callable_signature(index_type)),
        TypeNodeKind::Tuple(elements) => {
            elements.iter().find_map(first_anonymous_callable_signature)
        }
        TypeNodeKind::NamedTupleElement { type_node, .. } => {
            first_anonymous_callable_signature(type_node)
        }
        _ => None,
    }
}

fn pattern_bindings<'a>(pattern: &'a Pattern, bindings: &mut Vec<&'a Identifier>) {
    match &pattern.kind {
        PatternKind::Binding(identifier)
        | PatternKind::Type {
            binding: Some(identifier),
            ..
        } => bindings.push(identifier),
        PatternKind::Or(alternatives) => {
            if let Some(alternative) = alternatives.first() {
                pattern_bindings(alternative, bindings);
            }
        }
        PatternKind::Array(array) => {
            for element in &array.elements {
                pattern_bindings(element, bindings);
            }
        }
        PatternKind::Enum { payload, .. } => {
            if let Some(payload) = payload {
                for element in payload {
                    pattern_bindings(element, bindings);
                }
            }
        }
        PatternKind::Rest(inner) => pattern_bindings(inner, bindings),
        PatternKind::Type { binding: None, .. }
        | PatternKind::Wildcard
        | PatternKind::Hole
        | PatternKind::Literal(_)
        | PatternKind::SpecialConstant(_) => {}
    }
}

fn module_export_name_value(name: &ModuleExportName) -> String {
    match name {
        ModuleExportName::Identifier(identifier) => identifier.name.clone(),
        ModuleExportName::String(string) => string.value.clone(),
    }
}

fn declaration_export_names(statement: &Statement) -> Vec<String> {
    match &statement.kind {
        StatementKind::Function(function) => {
            if function.name.name.is_empty() {
                Vec::new()
            } else {
                vec![function.name.name.clone()]
            }
        }
        StatementKind::Class(class) => {
            if class.name.name.is_empty() {
                Vec::new()
            } else {
                vec![class.name.name.clone()]
            }
        }
        StatementKind::Enum(enum_declaration) => vec![enum_declaration.name.name.clone()],
        StatementKind::Interface(interface) => vec![interface.name.name.clone()],
        StatementKind::TypeAlias(type_alias) => vec![type_alias.name.name.clone()],
        StatementKind::Namespace(namespace) => namespace
            .name
            .segments
            .first()
            .map(|segment| vec![segment.name.clone()])
            .unwrap_or_default(),
        StatementKind::Annotation(annotation) => vec![annotation.name.name.clone()],
        StatementKind::Macro(macro_declaration) => vec![macro_declaration.name.name.clone()],
        StatementKind::Variable(variable) => {
            let mut names = Vec::new();
            for declaration in &variable.declarations {
                binding_pattern_names(&declaration.pattern, &mut names);
            }
            names
        }
        _ => Vec::new(),
    }
}

fn binding_pattern_names(pattern: &BindingPattern, names: &mut Vec<String>) {
    match pattern {
        BindingPattern::Identifier(identifier) => names.push(identifier.name.clone()),
        BindingPattern::Array(array) => {
            for element in &array.elements {
                match element {
                    ArrayBindingElement::Binding { pattern, .. } => {
                        binding_pattern_names(pattern, names);
                    }
                    ArrayBindingElement::Hole(_) => {}
                    ArrayBindingElement::Rest(rest) => {
                        binding_pattern_names(&rest.pattern, names);
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatementScope {
    Module,
    Namespace,
    Local,
}

fn validate_statement_placement(
    statements: &[Statement],
    scope: StatementScope,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Import(_) if scope == StatementScope::Local => {
                diagnostics.push(Diagnostic::error(
                    statement.span,
                    "`import` declarations are only allowed at module or namespace scope",
                ));
            }
            StatementKind::TypeAlias(_) if scope == StatementScope::Local => {
                diagnostics.push(Diagnostic::error(
                    statement.span,
                    "`type` aliases are only allowed at module or namespace scope, or inside a type calculation interface",
                ));
            }
            StatementKind::Export(export) => {
                if scope == StatementScope::Local {
                    diagnostics.push(Diagnostic::error(
                        statement.span,
                        "`export` declarations are only allowed at module or namespace scope",
                    ));
                }
                if scope != StatementScope::Module && export_declares_default(export) {
                    diagnostics.push(Diagnostic::error(
                        statement.span,
                        "`export default` is only allowed at module top level",
                    ));
                }
            }
            StatementKind::DeclareGlobal(declare_global) => {
                if scope != StatementScope::Module {
                    diagnostics.push(Diagnostic::error(
                        statement.span,
                        "`declare global` is only allowed at module top level",
                    ));
                }
                for body_statement in &declare_global.body {
                    if !matches!(body_statement.kind, StatementKind::Interface(_)) {
                        diagnostics.push(Diagnostic::error(
                            body_statement.span,
                            "`declare global` may only contain global interface extensions",
                        ));
                    }
                }
            }
            _ => {}
        }

        let mut visitor = PlacementNestedVisitor { diagnostics };
        visit_statement_expressions(statement, &mut visitor);

        if let StatementKind::Namespace(namespace) = &statement.kind {
            validate_statement_placement(&namespace.body, StatementScope::Namespace, diagnostics);
            continue;
        }

        if let StatementKind::Export(export) = &statement.kind {
            if let ExportKind::Declaration(declaration)
            | ExportKind::DefaultDeclaration(declaration) = &export.kind
            {
                validate_statement_placement(
                    std::slice::from_ref(declaration.as_ref()),
                    scope,
                    diagnostics,
                );
            }
            continue;
        }

        for child in validation_child_statements(statement) {
            validate_statement_placement(
                std::slice::from_ref(child),
                StatementScope::Local,
                diagnostics,
            );
        }
    }
}

fn export_declares_default(export: &ExportDeclaration) -> bool {
    match &export.kind {
        ExportKind::DefaultDeclaration(_) | ExportKind::DefaultExpression(_) => true,
        ExportKind::Named { specifiers, .. } => specifiers.iter().any(|specifier| {
            specifier
                .exported
                .as_ref()
                .unwrap_or(&specifier.local)
                .as_identifier()
                .is_some_and(|identifier| identifier.name == "default")
                || matches!(
                    specifier.exported.as_ref().unwrap_or(&specifier.local),
                    ModuleExportName::String(string) if string.value == "default"
                )
        }),
        ExportKind::All {
            namespace: Some(namespace),
            ..
        } => match namespace {
            ModuleExportName::Identifier(identifier) => identifier.name == "default",
            ModuleExportName::String(string) => string.value == "default",
        },
        ExportKind::Declaration(_)
        | ExportKind::All {
            namespace: None, ..
        } => false,
    }
}

trait NestedValidationVisitor {
    fn expression(&mut self, _expression: &Expression) {}

    fn statements(&mut self, _statements: &[Statement]) {}
}

struct PlacementNestedVisitor<'a> {
    diagnostics: &'a mut Vec<Diagnostic>,
}

impl NestedValidationVisitor for PlacementNestedVisitor<'_> {
    fn statements(&mut self, statements: &[Statement]) {
        validate_statement_placement(statements, StatementScope::Local, self.diagnostics);
    }
}

struct MemberConflictNestedVisitor<'a> {
    semantics: &'a AnnotationSemantics,
    diagnostics: &'a mut Vec<Diagnostic>,
}

impl NestedValidationVisitor for MemberConflictNestedVisitor<'_> {
    fn expression(&mut self, expression: &Expression) {
        let ExpressionKind::Class(class) = &expression.kind else {
            return;
        };
        let name = class
            .name
            .as_ref()
            .map_or("", |identifier| identifier.name.as_str());
        validate_class_member_conflicts(name, &class.members, self.semantics, self.diagnostics);
    }

    fn statements(&mut self, statements: &[Statement]) {
        validate_member_conflicts(statements, self.semantics, self.diagnostics);
    }
}

struct HeritageNestedVisitor<'a, 'b> {
    semantics: &'a AnnotationSemantics,
    local: &'a LocalHeritage<'b>,
    diagnostics: &'a mut Vec<Diagnostic>,
}

impl NestedValidationVisitor for HeritageNestedVisitor<'_, '_> {
    fn expression(&mut self, expression: &Expression) {
        if let ExpressionKind::Class(class) = &expression.kind {
            validate_class_expression_heritage(class, self.local, self.diagnostics);
        }
    }

    fn statements(&mut self, statements: &[Statement]) {
        validate_heritage_declarations(statements, self.semantics, self.diagnostics);
    }
}

fn visit_statement_expressions(statement: &Statement, visit: &mut impl NestedValidationVisitor) {
    match &statement.kind {
        StatementKind::Import(import) => {
            visit_annotations_nested(&import.annotations, visit);
        }
        StatementKind::Export(export) => {
            if let ExportKind::DefaultExpression(expression) = &export.kind {
                visit_expression_nested(expression, visit);
            }
        }
        StatementKind::Function(function) => {
            visit_annotations_nested(&function.annotations, visit);
            visit_parameters_nested(&function.parameters, visit);
        }
        StatementKind::Class(class) => {
            visit_annotations_nested(&class.annotations, visit);
            if let Some(ClassHeritage::Expression(expression)) = &class.extends {
                visit_expression_nested(expression, visit);
            }
            visit_class_members_expressions(&class.members, false, visit);
        }
        StatementKind::Enum(enum_declaration) => {
            visit_annotations_nested(&enum_declaration.annotations, visit);
            for member in &enum_declaration.members {
                if let Some(initializer) = &member.initializer {
                    visit_expression_nested(initializer, visit);
                }
            }
        }
        StatementKind::Interface(interface) => {
            visit_annotations_nested(&interface.annotations, visit);
            for member in &interface.members {
                visit_annotations_nested(&member.annotations, visit);
                match &member.kind {
                    InterfaceMemberKind::Field(field) => {
                        visit_member_name_nested(&field.name, visit);
                    }
                    InterfaceMemberKind::Method(method)
                    | InterfaceMemberKind::Getter(method)
                    | InterfaceMemberKind::Setter(method) => {
                        visit_member_name_nested(&method.name, visit);
                        visit_parameters_nested(&method.parameters, visit);
                    }
                    InterfaceMemberKind::TypeAlias(alias) => {
                        visit_annotations_nested(&alias.annotations, visit);
                    }
                    InterfaceMemberKind::IndexSignature(_)
                    | InterfaceMemberKind::CallSignature(_)
                    | InterfaceMemberKind::ConstructSignature(_)
                    | InterfaceMemberKind::Return(_) => {}
                }
            }
        }
        StatementKind::TypeAlias(alias) => {
            visit_annotations_nested(&alias.annotations, visit);
        }
        StatementKind::Namespace(namespace) => {
            visit_annotations_nested(&namespace.annotations, visit);
        }
        StatementKind::Annotation(annotation) => {
            visit_annotations_nested(&annotation.annotations, visit);
            if let Some(constructor) = &annotation.constructor {
                visit_parameters_nested(&constructor.parameters, visit);
            }
        }
        StatementKind::Macro(macro_declaration) => {
            visit_annotations_nested(&macro_declaration.annotations, visit);
            visit_parameters_nested(&macro_declaration.parameters, visit);
        }
        StatementKind::DeclareGlobal(_) => {}
        StatementKind::Variable(variable) => visit_variable_nested(variable, visit),
        StatementKind::Return(return_statement) => {
            if let Some(argument) = &return_statement.argument {
                visit_expression_nested(argument, visit);
            }
        }
        StatementKind::If(if_statement) => {
            visit_expression_nested(&if_statement.condition, visit);
        }
        StatementKind::While(while_statement) => {
            visit_expression_nested(&while_statement.condition, visit);
        }
        StatementKind::DoWhile(do_while_statement) => {
            visit_expression_nested(&do_while_statement.condition, visit);
        }
        StatementKind::For(for_statement) => {
            match &for_statement.initializer {
                Some(ForInitializer::Variable(variable)) => {
                    visit_variable_nested(variable, visit);
                }
                Some(ForInitializer::Expression(expression)) => {
                    visit_expression_nested(expression, visit);
                }
                None => {}
            }
            if let Some(condition) = &for_statement.condition {
                visit_expression_nested(condition, visit);
            }
            if let Some(update) = &for_statement.update {
                visit_expression_nested(update, visit);
            }
        }
        StatementKind::ForIn(for_in_statement) => {
            visit_for_each_binding_nested(&for_in_statement.binding, visit);
            visit_expression_nested(&for_in_statement.expression, visit);
        }
        StatementKind::ForOf(for_of_statement) => {
            visit_for_each_binding_nested(&for_of_statement.binding, visit);
            visit_expression_nested(&for_of_statement.expression, visit);
        }
        StatementKind::Try(try_statement) => {
            for clause in &try_statement.catch_clauses {
                if let Some(parameter) = &clause.parameter {
                    if let Some(guard) = &parameter.guard {
                        visit_expression_nested(guard, visit);
                    }
                }
            }
        }
        StatementKind::Using(using_statement) => {
            for declaration in &using_statement.declarations {
                visit_expression_nested(&declaration.initializer, visit);
            }
        }
        StatementKind::Block(_)
        | StatementKind::Break(_)
        | StatementKind::Continue(_)
        | StatementKind::Empty => {}
        StatementKind::Expression(statement) => {
            visit_expression_nested(&statement.expression, visit);
        }
    }
}

fn visit_expression_nested(expression: &Expression, visit: &mut impl NestedValidationVisitor) {
    visit.expression(expression);
    match &expression.kind {
        ExpressionKind::Identifier(_)
        | ExpressionKind::NumberLiteral(_)
        | ExpressionKind::BigIntLiteral(_)
        | ExpressionKind::StringLiteral(_)
        | ExpressionKind::BooleanLiteral(_)
        | ExpressionKind::NullLiteral
        | ExpressionKind::UndefinedLiteral
        | ExpressionKind::This
        | ExpressionKind::Super => {}
        ExpressionKind::ArrayLiteral(elements) => {
            for element in elements {
                match element {
                    ArrayElement::Expression(expression) => {
                        visit_expression_nested(expression, visit);
                    }
                    ArrayElement::Spread(spread) => {
                        visit_expression_nested(&spread.argument, visit);
                    }
                    ArrayElement::Hole => {}
                }
            }
        }
        ExpressionKind::Unary { operand, .. }
        | ExpressionKind::Update { operand, .. }
        | ExpressionKind::Await(operand)
        | ExpressionKind::Parenthesized(operand) => visit_expression_nested(operand, visit),
        ExpressionKind::Binary { left, right, .. } => {
            visit_expression_nested(left, visit);
            visit_expression_nested(right, visit);
        }
        ExpressionKind::InstanceOf { value, .. } => visit_expression_nested(value, visit),
        ExpressionKind::Conditional {
            condition,
            when_true,
            when_false,
        } => {
            visit_expression_nested(condition, visit);
            visit_expression_nested(when_true, visit);
            visit_expression_nested(when_false, visit);
        }
        ExpressionKind::Assignment { target, value, .. } => {
            visit_expression_nested(target, visit);
            visit_expression_nested(value, visit);
        }
        ExpressionKind::Call {
            callee,
            arguments,
            trailing_closure,
            ..
        }
        | ExpressionKind::New {
            callee,
            arguments,
            trailing_closure,
            ..
        } => {
            visit_expression_nested(callee, visit);
            visit_call_arguments_nested(arguments, visit);
            if let Some(closure) = trailing_closure {
                visit_arrow_nested(closure, visit);
            }
        }
        ExpressionKind::Member { object, .. } => visit_expression_nested(object, visit),
        ExpressionKind::Index { object, index, .. } => {
            visit_expression_nested(object, visit);
            visit_expression_nested(index, visit);
        }
        ExpressionKind::Yield(yield_expression) => {
            if let Some(argument) = &yield_expression.argument {
                visit_expression_nested(argument, visit);
            }
        }
        ExpressionKind::Arrow(arrow) => visit_arrow_nested(arrow, visit),
        ExpressionKind::Function(function) => visit_function_expression_nested(function, visit),
        ExpressionKind::Class(class) => visit_class_expression_nested(class, visit),
        ExpressionKind::Import(import) => visit_expression_nested(&import.argument, visit),
        ExpressionKind::As { expression, .. } => visit_expression_nested(expression, visit),
        ExpressionKind::Match(match_expression) => {
            visit_expression_nested(&match_expression.subject, visit);
            for arm in &match_expression.arms {
                if let Some(guard) = &arm.guard {
                    visit_expression_nested(guard, visit);
                }
                match &arm.body {
                    MatchArmBody::Expression(expression) => {
                        visit_expression_nested(expression, visit);
                    }
                    MatchArmBody::Block(block) => {
                        visit.statements(&block.statements);
                    }
                }
            }
        }
        ExpressionKind::Template(template) => {
            for expression in &template.expressions {
                visit_expression_nested(expression, visit);
            }
        }
        ExpressionKind::Quote(quote) => {
            for item in &quote.body.items {
                if let QuoteItem::Interpolation(interpolation) = item {
                    visit_expression_nested(&interpolation.expression, visit);
                }
            }
        }
        ExpressionKind::Annotation(annotation) => {
            visit_annotation_nested(annotation, visit);
        }
    }
}

fn visit_annotations_nested(annotations: &[Annotation], visit: &mut impl NestedValidationVisitor) {
    for annotation in annotations {
        visit_annotation_nested(annotation, visit);
    }
}

fn visit_annotation_nested(annotation: &Annotation, visit: &mut impl NestedValidationVisitor) {
    for argument in &annotation.arguments {
        match argument {
            AnnotationArgument::Expression(expression) => {
                visit_expression_nested(expression, visit);
            }
            AnnotationArgument::Spread(spread) => {
                visit_expression_nested(&spread.argument, visit);
            }
            AnnotationArgument::Type(_) => {}
        }
    }
}

fn visit_parameters_nested(parameters: &[Parameter], visit: &mut impl NestedValidationVisitor) {
    for parameter in parameters {
        visit_annotations_nested(&parameter.annotations, visit);
        visit_binding_pattern_nested(&parameter.pattern, visit);
        if let Some(default_value) = &parameter.default_value {
            visit_expression_nested(default_value, visit);
        }
    }
}

fn visit_binding_pattern_nested(
    pattern: &BindingPattern,
    visit: &mut impl NestedValidationVisitor,
) {
    let BindingPattern::Array(array) = pattern else {
        return;
    };
    for element in &array.elements {
        match element {
            ArrayBindingElement::Binding {
                pattern,
                default_value,
                ..
            } => {
                visit_binding_pattern_nested(pattern, visit);
                if let Some(default_value) = default_value {
                    visit_expression_nested(default_value, visit);
                }
            }
            ArrayBindingElement::Rest(rest) => {
                visit_binding_pattern_nested(&rest.pattern, visit);
            }
            ArrayBindingElement::Hole(_) => {}
        }
    }
}

fn visit_variable_nested(variable: &VariableStatement, visit: &mut impl NestedValidationVisitor) {
    for declaration in &variable.declarations {
        visit_binding_pattern_nested(&declaration.pattern, visit);
        if let Some(initializer) = &declaration.initializer {
            visit_expression_nested(initializer, visit);
        }
    }
}

fn visit_for_each_binding_nested(
    binding: &ForEachBinding,
    visit: &mut impl NestedValidationVisitor,
) {
    match binding {
        ForEachBinding::Variable(variable) => visit_variable_nested(variable, visit),
        ForEachBinding::Expression(expression) => visit_expression_nested(expression, visit),
    }
}

fn visit_call_arguments_nested(
    arguments: &[CallArgument],
    visit: &mut impl NestedValidationVisitor,
) {
    for argument in arguments {
        match argument {
            CallArgument::Expression(expression) => visit_expression_nested(expression, visit),
            CallArgument::Spread(spread) => visit_expression_nested(&spread.argument, visit),
        }
    }
}

fn visit_member_name_nested(name: &MemberName, visit: &mut impl NestedValidationVisitor) {
    if let MemberName::Computed(expression) = name {
        visit_expression_nested(expression, visit);
    }
}

fn visit_class_members_expressions(
    members: &[ClassMember],
    include_bodies: bool,
    visit: &mut impl NestedValidationVisitor,
) {
    for member in members {
        visit_annotations_nested(&member.annotations, visit);
        match &member.kind {
            ClassMemberKind::Field(field) => {
                visit_member_name_nested(&field.name, visit);
                if let Some(initializer) = &field.initializer {
                    visit_expression_nested(initializer, visit);
                }
            }
            ClassMemberKind::Method(method) => {
                visit_member_name_nested(&method.name, visit);
                visit_parameters_nested(&method.parameters, visit);
                if include_bodies {
                    visit.statements(&method.body.statements);
                }
            }
            ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                visit_member_name_nested(&accessor.name, visit);
                visit_parameters_nested(&accessor.parameters, visit);
                if include_bodies {
                    if let Some(body) = &accessor.body {
                        visit.statements(&body.statements);
                    }
                }
            }
            ClassMemberKind::Constructor(constructor) => {
                visit_parameters_nested(&constructor.parameters, visit);
                if include_bodies {
                    visit.statements(&constructor.body.statements);
                }
            }
            ClassMemberKind::IndexSignature(_) => {}
            ClassMemberKind::StaticBlock(block) => {
                if include_bodies {
                    visit.statements(&block.body.statements);
                }
            }
        }
    }
}

fn visit_arrow_nested(arrow: &ArrowFunctionExpression, visit: &mut impl NestedValidationVisitor) {
    visit_parameters_nested(&arrow.parameters, visit);
    match &arrow.body {
        ArrowFunctionBody::Expression(expression) => visit_expression_nested(expression, visit),
        ArrowFunctionBody::Block(block) => {
            visit.statements(&block.statements);
        }
    }
}

fn visit_function_expression_nested(
    function: &FunctionExpression,
    visit: &mut impl NestedValidationVisitor,
) {
    visit_parameters_nested(&function.parameters, visit);
    visit.statements(&function.body.statements);
}

fn visit_class_expression_nested(
    class: &ClassExpression,
    visit: &mut impl NestedValidationVisitor,
) {
    if let Some(ClassHeritage::Expression(expression)) = &class.extends {
        visit_expression_nested(expression, visit);
    }
    visit_class_members_expressions(&class.members, true, visit);
}

fn validation_child_statements(statement: &Statement) -> Vec<&Statement> {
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
        StatementKind::Annotation(annotation) => {
            if let Some(constructor) = &annotation.constructor {
                children.extend(constructor.body.statements.iter());
            }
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

fn is_valid_assignment_target(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Identifier(_) => true,
        ExpressionKind::Member { .. } | ExpressionKind::Index { .. } => {
            is_valid_simple_assignment_target(expression)
        }
        ExpressionKind::Parenthesized(inner) => is_valid_simple_assignment_target(inner),
        ExpressionKind::ArrayLiteral(elements) => {
            let rest = elements
                .iter()
                .position(|element| matches!(element, ArrayElement::Spread(_)));
            if rest.is_some_and(|index| index + 1 != elements.len()) {
                return false;
            }
            elements.iter().all(|element| match element {
                ArrayElement::Expression(expression) => {
                    is_valid_array_assignment_element(expression)
                }
                ArrayElement::Spread(spread) => is_valid_assignment_target(&spread.argument),
                ArrayElement::Hole => true,
            })
        }
        _ => false,
    }
}

fn is_valid_array_assignment_element(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Assignment {
            target,
            operator: AssignmentOperator::Assign,
            ..
        } => is_valid_assignment_target(target),
        _ => is_valid_assignment_target(expression),
    }
}

fn is_valid_update_target(expression: &Expression) -> bool {
    is_valid_simple_assignment_target(expression)
}

fn is_valid_simple_assignment_target(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Identifier(_) => true,
        ExpressionKind::Member {
            object, optional, ..
        }
        | ExpressionKind::Index {
            object, optional, ..
        } => !optional && !target_path_contains_optional_chain(object),
        ExpressionKind::Parenthesized(inner) => is_valid_simple_assignment_target(inner),
        _ => false,
    }
}

fn target_path_contains_optional_chain(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Member {
            object, optional, ..
        }
        | ExpressionKind::Index {
            object, optional, ..
        } => *optional || target_path_contains_optional_chain(object),
        ExpressionKind::Call {
            callee, optional, ..
        } => *optional || target_path_contains_optional_chain(callee),
        ExpressionKind::New { callee, .. } => target_path_contains_optional_chain(callee),
        _ => false,
    }
}

fn is_readonly_type_operand(type_node: &TypeNode) -> bool {
    match &type_node.kind {
        TypeNodeKind::Array(_) | TypeNodeKind::Tuple(_) => true,
        TypeNodeKind::Parenthesized(inner) => is_readonly_type_operand(inner),
        _ => false,
    }
}

fn type_node_is_never(type_node: &TypeNode) -> bool {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } => name.name == "never" && arguments.is_empty(),
        TypeNodeKind::Parenthesized(inner) => type_node_is_never(inner),
        _ => false,
    }
}

fn type_computation_contains_return(block: &TypeComputationBlock) -> bool {
    block
        .statements
        .iter()
        .any(type_computation_statement_contains_return)
}

fn is_type_computation_condition(condition: &TypeNode) -> bool {
    match &condition.kind {
        TypeNodeKind::Parenthesized(inner) => is_type_computation_condition(inner),
        TypeNodeKind::Literal(TypeLiteral::Boolean(_)) | TypeNodeKind::Comparison { .. } => true,
        _ => false,
    }
}

fn type_computation_statement_contains_return(statement: &TypeComputationStatement) -> bool {
    match statement {
        TypeComputationStatement::Return(_) => true,
        TypeComputationStatement::If(if_statement) => {
            type_computation_contains_return(&if_statement.then_branch)
                || if_statement
                    .else_branch
                    .as_ref()
                    .is_some_and(|else_branch| {
                        type_computation_statement_contains_return(else_branch)
                    })
        }
        TypeComputationStatement::Block(block) => type_computation_contains_return(block),
        TypeComputationStatement::TypeAlias(_) => false,
    }
}

fn type_computation_contains_type_alias(block: &TypeComputationBlock) -> bool {
    block
        .statements
        .iter()
        .any(type_computation_statement_contains_type_alias)
}

fn type_computation_statement_contains_type_alias(statement: &TypeComputationStatement) -> bool {
    match statement {
        TypeComputationStatement::TypeAlias(_) => true,
        TypeComputationStatement::If(if_statement) => {
            type_computation_contains_type_alias(&if_statement.then_branch)
                || if_statement
                    .else_branch
                    .as_ref()
                    .is_some_and(|else_branch| {
                        type_computation_statement_contains_type_alias(else_branch)
                    })
        }
        TypeComputationStatement::Block(block) => type_computation_contains_type_alias(block),
        TypeComputationStatement::Return(_) => false,
    }
}
