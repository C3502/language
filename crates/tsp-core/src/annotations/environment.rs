//! Annotations: environment.

use super::*;

#[derive(Debug, Default)]
pub(super) struct TypeEnvironment {
    pub(super) cast_types: crate::evaluation::CastBindings,
    pub(super) annotations: HashSet<String>,
    pub(super) enums: HashMap<String, EnumDeclaration>,
    pub(super) classes: HashSet<String>,
    pub(super) interfaces: HashMap<String, InterfaceDeclaration>,
    pub(super) aliases: HashMap<String, AliasInfo>,
    pub(super) imports: HashMap<String, ImportedType>,
    pub(super) ast_namespaces: HashSet<String>,
    pub(super) namespaces: HashSet<String>,
    pub(super) runtime_values: HashSet<String>,
}

#[derive(Debug, Clone)]
pub(super) struct AliasInfo {
    pub(super) type_parameters: Vec<TypeParameter>,
    pub(super) target: Option<TypeNode>,
}

#[derive(Debug, Clone)]
pub(super) struct ImportedType {
    pub(super) canonical: String,
    pub(super) module: String,
}

impl TypeEnvironment {
    pub(super) fn collect(statements: &[Statement]) -> Self {
        let mut environment = Self {
            cast_types: crate::evaluation::CastBindings::from_statements(statements),
            ..Self::default()
        };
        for statement in statements {
            environment.collect_statement(statement);
        }
        environment
    }

    pub(super) fn collect_statement(&mut self, statement: &Statement) {
        match &statement.kind {
            StatementKind::Import(import) => self.collect_import(import),
            StatementKind::Annotation(annotation) => {
                self.annotations.insert(annotation.name.name.clone());
            }
            StatementKind::Enum(enum_declaration) => {
                self.enums
                    .insert(enum_declaration.name.name.clone(), enum_declaration.clone());
            }
            StatementKind::Class(class) => {
                self.classes.insert(class.name.name.clone());
                self.runtime_values.insert(class.name.name.clone());
            }
            StatementKind::Interface(interface) => {
                self.interfaces
                    .insert(interface.name.name.clone(), interface.clone());
            }
            StatementKind::TypeAlias(type_alias) => {
                self.aliases.insert(
                    type_alias.name.name.clone(),
                    AliasInfo {
                        type_parameters: type_alias.type_parameters.clone(),
                        target: type_alias.alias_type().cloned(),
                    },
                );
            }
            StatementKind::Namespace(namespace) => {
                if let Some(first) = namespace.name.segments.first() {
                    self.namespaces.insert(first.name.clone());
                }
            }
            StatementKind::Function(function) => {
                self.runtime_values.insert(function.name.name.clone());
            }
            StatementKind::Variable(variable) => {
                for declaration in &variable.declarations {
                    collect_binding_names_set(&declaration.pattern, &mut self.runtime_values);
                }
            }
            _ => {}
        }

        for child in statement_child_statements(statement) {
            self.collect_statement(child);
        }
    }

    pub(super) fn collect_import(&mut self, import: &ImportDeclaration) {
        let module = import.source.value.as_str();
        if let Some(namespace) = &import.namespace_import {
            if module == "std/ast" {
                self.ast_namespaces.insert(namespace.name.clone());
            }
            self.imports.insert(
                namespace.name.clone(),
                ImportedType {
                    canonical: "*".to_owned(),
                    module: module.to_owned(),
                },
            );
        }
        for specifier in &import.named_imports {
            let Some(imported) = specifier.imported.as_identifier() else {
                continue;
            };
            let local = specifier.local.as_ref().unwrap_or(imported);
            self.imports.insert(
                local.name.clone(),
                ImportedType {
                    canonical: imported.name.clone(),
                    module: module.to_owned(),
                },
            );
        }
    }

    pub(super) fn has_local_declaration(&self, name: &str) -> bool {
        self.annotations.contains(name)
            || self.enums.contains_key(name)
            || self.classes.contains(name)
            || self.interfaces.contains_key(name)
            || self.aliases.contains_key(name)
            || self.namespaces.contains(name)
            || self.runtime_values.contains(name)
    }
}

pub(crate) fn annotation_rule_from_declaration(
    annotation: &AnnotationDeclaration,
    statements: &[Statement],
    imports: Option<&LinkedImportEnvironment>,
) -> UserAnnotationRule {
    let mut import_semantics = AnnotationSemantics::default();
    import_semantics.collect_constant_imports(statements, imports);
    import_semantics.collect_import_bindings(statements, imports);
    let local_names = collect_local_annotation_names(statements);
    let mut targets = None;
    let mut retention = AnnotationRetention::Source;
    let mut inherited = false;
    let mut repeatable = false;
    let mut default_values = Vec::new();
    for meta in &annotation.annotations {
        let Some(first) = meta.name.segments.first() else {
            continue;
        };
        if local_names.contains(&first.name) {
            continue;
        }
        let AnnotationSymbol::MetaAnnotation(kind) =
            import_semantics.resolve_annotation(&meta.name)
        else {
            continue;
        };
        match kind {
            MetaAnnotation::Target => {
                let mut union = HashSet::new();
                let mut valid = !meta.arguments.is_empty();
                for argument in &meta.arguments {
                    let AnnotationArgument::Expression(expression) = argument else {
                        valid = false;
                        continue;
                    };
                    let Some(target_name) =
                        import_semantics.std_enum_member(expression, StdEnum::AnnotationTarget)
                    else {
                        valid = false;
                        continue;
                    };
                    let Some(target) = AnnotationTarget::from_name(target_name) else {
                        valid = false;
                        continue;
                    };
                    union.insert(target);
                }
                if valid {
                    targets.get_or_insert_with(HashSet::new).extend(union);
                }
            }
            MetaAnnotation::Repeatable => repeatable = true,
            MetaAnnotation::Inherited => inherited = true,
            MetaAnnotation::Retention => {
                if let [AnnotationArgument::Expression(expression)] = meta.arguments.as_slice() {
                    if let Some(policy) = import_semantics
                        .std_enum_member(expression, StdEnum::AnnotationRetention)
                        .and_then(AnnotationRetention::from_name)
                    {
                        retention = policy;
                    }
                }
            }
        }
    }

    if let Some(constructor) = &annotation.constructor {
        let environment = TypeEnvironment::collect(statements);
        let mut validator = AnnotationValidator {
            metadata: ModuleAnnotations::default(),
            semantics: &import_semantics,
            environment: &environment,
            diagnostics: Vec::new(),
            constant_scopes: vec![constant_scope_for_statements(statements)],
            evaluating_initializers: Vec::new(),
            compile_time: None,
        };
        for parameter in &constructor.parameters {
            default_values.push(parameter.default_value.as_ref().map(|expression| {
                match validator.evaluate_constant(expression) {
                    Ok(value) => AnnotationDefault::Value(value),
                    // Project helpers and imported constants require the linked definition module.
                    Err(_) => AnnotationDefault::Deferred(std::sync::Arc::new(expression.clone())),
                }
            }));
        }
    }

    UserAnnotationRule {
        identity: format!(
            "local:{}@{}",
            annotation.name.name, annotation.name.span.start
        ),
        targets,
        retention,
        inherited,
        repeatable,
        required_parameters: annotation.constructor.as_ref().map_or(0, |constructor| {
            constructor
                .parameters
                .iter()
                .filter(|parameter| {
                    !parameter.optional && !parameter.is_rest && parameter.default_value.is_none()
                })
                .count()
        }),
        maximum_parameters: match &annotation.constructor {
            Some(constructor)
                if constructor
                    .parameters
                    .iter()
                    .any(|parameter| parameter.is_rest) =>
            {
                None
            }
            Some(constructor) => Some(constructor.parameters.len()),
            None => Some(0),
        },
        parameters: annotation
            .constructor
            .as_ref()
            .map(|constructor| {
                constructor
                    .parameters
                    .iter()
                    .enumerate()
                    .map(|(index, parameter)| AnnotationParameterRule {
                        type_node: parameter.type_node.clone(),
                        default_value: default_values.get(index).cloned().flatten(),
                        is_optional: parameter.optional,
                        is_rest: parameter.is_rest,
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

pub(super) enum ConstantBinding<'a> {
    Initializer(&'a Expression),
    Value(ConstantValue),
    Enum(&'a EnumDeclaration),
    Class(Span),
    Runtime,
}

pub(super) type ConstantScope<'a> = HashMap<String, ConstantBinding<'a>>;

pub(super) fn constant_scope_for_statements(statements: &[Statement]) -> ConstantScope<'_> {
    let mut scope = ConstantScope::new();
    for statement in statements {
        collect_constant_bindings(statement, &mut scope);
    }
    scope
}

pub(crate) fn declared_value_bindings(statements: &[Statement]) -> HashSet<String> {
    constant_scope_for_statements(statements)
        .into_keys()
        .collect()
}

pub(super) fn collect_constant_bindings<'a>(
    statement: &'a Statement,
    scope: &mut ConstantScope<'a>,
) {
    let runtime_name = match &statement.kind {
        StatementKind::Export(export) => {
            if let ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) =
                &export.kind
            {
                collect_constant_bindings(inner, scope);
            }
            return;
        }
        StatementKind::Variable(variable) => {
            collect_variable_bindings(variable, scope);
            return;
        }
        StatementKind::Enum(declaration) => {
            scope.insert(
                declaration.name.name.clone(),
                ConstantBinding::Enum(declaration),
            );
            return;
        }
        StatementKind::Using(using) => {
            scope.extend(
                using
                    .declarations
                    .iter()
                    .map(|declaration| (declaration.name.name.clone(), ConstantBinding::Runtime)),
            );
            return;
        }
        StatementKind::Class(class) => {
            scope.insert(
                class.name.name.clone(),
                ConstantBinding::Class(class.name.span),
            );
            return;
        }
        StatementKind::Function(function) => Some(&function.name),
        StatementKind::Namespace(namespace) => namespace.name.segments.first(),
        StatementKind::Annotation(annotation) => Some(&annotation.name),
        StatementKind::Macro(macro_declaration) => Some(&macro_declaration.name),
        _ => None,
    };
    if let Some(name) = runtime_name {
        scope.insert(name.name.clone(), ConstantBinding::Runtime);
    }
}

pub(super) fn collect_variable_bindings<'a>(
    variable: &'a VariableStatement,
    scope: &mut ConstantScope<'a>,
) {
    for declaration in &variable.declarations {
        if variable.kind == VariableKind::Const {
            if let (Some(name), Some(initializer)) = (
                declaration.pattern.as_identifier(),
                &declaration.initializer,
            ) {
                scope.insert(name.name.clone(), ConstantBinding::Initializer(initializer));
                continue;
            }
        }
        collect_runtime_bindings(&declaration.pattern, scope);
    }
}

pub(super) fn collect_runtime_bindings(pattern: &BindingPattern, scope: &mut ConstantScope<'_>) {
    let mut names = HashSet::new();
    collect_binding_names_set(pattern, &mut names);
    scope.extend(
        names
            .into_iter()
            .map(|name| (name, ConstantBinding::Runtime)),
    );
}

pub(super) fn collect_runtime_pattern_bindings(pattern: &Pattern, scope: &mut ConstantScope<'_>) {
    match &pattern.kind {
        PatternKind::Binding(name)
        | PatternKind::Type {
            binding: Some(name),
            ..
        } => {
            scope.insert(name.name.clone(), ConstantBinding::Runtime);
        }
        PatternKind::Or(patterns)
        | PatternKind::Enum {
            payload: Some(patterns),
            ..
        }
        | PatternKind::Array(ArrayPattern {
            elements: patterns, ..
        }) => {
            for pattern in patterns {
                collect_runtime_pattern_bindings(pattern, scope);
            }
        }
        PatternKind::Rest(inner) => collect_runtime_pattern_bindings(inner, scope),
        _ => {}
    }
}
