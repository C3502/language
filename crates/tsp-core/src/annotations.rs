use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use crate::stdlib;
use std::collections::{HashMap, HashSet};

const META_ANNOTATIONS: [&str; 4] = ["Target", "Retention", "Repeatable", "Inherited"];
const BUILTIN_ANNOTATIONS: [&str; 5] = [
    "Target",
    "Retention",
    "Repeatable",
    "Inherited",
    "Transparent",
];
const BUILTIN_CONDITIONAL_ANNOTATIONS: [&str; 3] = ["Evaluation", "Platform", "Architecture"];
const ANNOTATION_PARAMETER_TYPE_CODE: &str = "annotation-parameter-type";
const ANNOTATION_CONSTRUCTOR_CODE: &str = "annotation-constructor";
const MACRO_TARGET_TYPE_CODE: &str = "macro-target-type";
const MACRO_RETURN_TYPE_CODE: &str = "macro-return-type";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(clippy::enum_variant_names)]
enum AnnotationTarget {
    ClassDeclaration,
    ClassMethodDeclaration,
    ClassMethodParameterDeclaration,
    ClassGetterDeclaration,
    ClassSetterDeclaration,
    ClassFieldDeclaration,
    InterfaceDeclaration,
    InterfaceMethodDeclaration,
    InterfaceMethodParameterDeclaration,
    InterfaceGetterDeclaration,
    InterfaceSetterDeclaration,
    InterfaceFieldDeclaration,
    EnumDeclaration,
    FunctionDeclaration,
    FunctionParameterDeclaration,
}

impl AnnotationTarget {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "ClassDeclaration" => Self::ClassDeclaration,
            "ClassMethodDeclaration" => Self::ClassMethodDeclaration,
            "ClassMethodParameterDeclaration" => Self::ClassMethodParameterDeclaration,
            "ClassGetterDeclaration" => Self::ClassGetterDeclaration,
            "ClassSetterDeclaration" => Self::ClassSetterDeclaration,
            "ClassFieldDeclaration" => Self::ClassFieldDeclaration,
            "InterfaceDeclaration" => Self::InterfaceDeclaration,
            "InterfaceMethodDeclaration" => Self::InterfaceMethodDeclaration,
            "InterfaceMethodParameterDeclaration" => Self::InterfaceMethodParameterDeclaration,
            "InterfaceGetterDeclaration" => Self::InterfaceGetterDeclaration,
            "InterfaceSetterDeclaration" => Self::InterfaceSetterDeclaration,
            "InterfaceFieldDeclaration" => Self::InterfaceFieldDeclaration,
            "EnumDeclaration" => Self::EnumDeclaration,
            "FunctionDeclaration" => Self::FunctionDeclaration,
            "FunctionParameterDeclaration" => Self::FunctionParameterDeclaration,
            _ => return None,
        })
    }

    fn description(self) -> &'static str {
        match self {
            Self::ClassDeclaration => "class declaration",
            Self::ClassMethodDeclaration => "class method declaration",
            Self::ClassMethodParameterDeclaration => "class method parameter declaration",
            Self::ClassGetterDeclaration => "class getter declaration",
            Self::ClassSetterDeclaration => "class setter declaration",
            Self::ClassFieldDeclaration => "class field declaration",
            Self::InterfaceDeclaration => "interface declaration",
            Self::InterfaceMethodDeclaration => "interface method declaration",
            Self::InterfaceMethodParameterDeclaration => "interface method parameter declaration",
            Self::InterfaceGetterDeclaration => "interface getter declaration",
            Self::InterfaceSetterDeclaration => "interface setter declaration",
            Self::InterfaceFieldDeclaration => "interface field declaration",
            Self::EnumDeclaration => "enum declaration",
            Self::FunctionDeclaration => "function declaration",
            Self::FunctionParameterDeclaration => "function parameter declaration",
        }
    }
}

#[derive(Debug, Clone)]
struct UserAnnotationRule {
    targets: Option<HashSet<AnnotationTarget>>,
    repeatable: bool,
    required_parameters: usize,
    maximum_parameters: Option<usize>,
    parameters: Vec<AnnotationParameterRule>,
}

#[derive(Debug, Clone)]
struct AnnotationParameterRule {
    type_node: Option<TypeNode>,
    is_rest: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum ConstantValue {
    Number(f64),
    BigInt(i128),
    String(String),
    Boolean(bool),
    Null,
    Undefined,
    Array(Vec<ConstantValue>),
    Enum {
        name: String,
        member: String,
    },
    Annotation {
        name: String,
        arguments: Vec<ConstantValue>,
    },
}

impl ConstantValue {
    fn category(&self) -> &'static str {
        match self {
            Self::Number(_) => "Number",
            Self::BigInt(_) => "BigInt",
            Self::String(_) => "String",
            Self::Boolean(_) => "Boolean",
            Self::Null => "null",
            Self::Undefined => "undefined",
            Self::Array(_) => "Array",
            Self::Enum { .. } => "constant enum",
            Self::Annotation { .. } => "nested annotation",
        }
    }
}

#[derive(Debug, Clone)]
struct EvaluatedConstant {
    span: Span,
    value: ConstantValue,
}

#[derive(Debug, Clone)]
struct ConstantEvaluationError {
    span: Span,
    message: String,
}

impl ConstantEvaluationError {
    fn new(span: Span, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
        }
    }
}

pub(crate) struct AnnotationValidation {
    pub diagnostics: Vec<Diagnostic>,
    pub shadowed_builtins: HashSet<String>,
}

pub(crate) fn validate(source_file: &SourceFile) -> AnnotationValidation {
    let shadowed_builtins = collect_local_annotation_names(&source_file.statements);
    let local_macro_names = collect_local_macro_names(&source_file.statements);
    let environment = TypeEnvironment::collect(&source_file.statements, &shadowed_builtins);
    let rules = collect_rules(&source_file.statements, &shadowed_builtins);
    let mut validator = AnnotationValidator {
        rules: &rules,
        shadowed_builtins: &shadowed_builtins,
        local_macro_names: &local_macro_names,
        environment: &environment,
        diagnostics: Vec::new(),
    };
    validator.check_statements(&source_file.statements);
    AnnotationValidation {
        diagnostics: validator.diagnostics,
        shadowed_builtins,
    }
}

fn collect_local_macro_names(statements: &[Statement]) -> HashSet<String> {
    let mut names = HashSet::new();
    for statement in statements {
        collect_local_macro_names_from_statement(statement, &mut names);
    }
    names
}

fn collect_local_macro_names_from_statement(statement: &Statement, names: &mut HashSet<String>) {
    if let StatementKind::Macro(macro_declaration) = &statement.kind {
        names.insert(macro_declaration.name.name.clone());
    }
    for child in statement_child_statements(statement) {
        collect_local_macro_names_from_statement(child, names);
    }
}

pub(crate) fn collect_local_annotation_names(statements: &[Statement]) -> HashSet<String> {
    let mut names = HashSet::new();
    for statement in statements {
        collect_local_names_from_statement(statement, &mut names);
    }
    names
}

fn collect_local_names_from_statement(statement: &Statement, names: &mut HashSet<String>) {
    match &statement.kind {
        StatementKind::Annotation(annotation) => {
            names.insert(annotation.name.name.clone());
        }
        StatementKind::Macro(macro_declaration) => {
            names.insert(macro_declaration.name.name.clone());
        }
        _ => {}
    }
    for child in statement_child_statements(statement) {
        collect_local_names_from_statement(child, names);
    }
}

#[derive(Debug, Default)]
struct TypeEnvironment {
    annotations: HashSet<String>,
    enums: HashMap<String, EnumInfo>,
    classes: HashSet<String>,
    interfaces: HashMap<String, InterfaceInfo>,
    aliases: HashMap<String, AliasInfo>,
    imports: HashMap<String, ImportedType>,
    ast_namespaces: HashSet<String>,
    namespaces: HashSet<String>,
    runtime_values: HashSet<String>,
}

#[derive(Debug, Clone)]
struct EnumInfo {
    constant: bool,
    members: HashSet<String>,
}

#[derive(Debug, Clone)]
struct InterfaceInfo {
    transparent: bool,
    type_parameters: Vec<TypeParameter>,
    extends: Vec<TypeNode>,
}

#[derive(Debug, Clone)]
struct AliasInfo {
    type_parameters: Vec<TypeParameter>,
    target: TypeNode,
}

#[derive(Debug, Clone)]
struct ImportedType {
    canonical: String,
    module: String,
}

impl TypeEnvironment {
    fn collect(statements: &[Statement], shadowed_builtins: &HashSet<String>) -> Self {
        let mut environment = Self::default();
        for statement in statements {
            environment.collect_statement(statement, shadowed_builtins);
        }
        environment
    }

    fn collect_statement(&mut self, statement: &Statement, shadowed_builtins: &HashSet<String>) {
        match &statement.kind {
            StatementKind::Import(import) => self.collect_import(import),
            StatementKind::Annotation(annotation) => {
                self.annotations.insert(annotation.name.name.clone());
            }
            StatementKind::Enum(enum_declaration) => {
                let constant = enum_declaration
                    .members
                    .iter()
                    .all(|member| member.fields.is_none());
                self.enums.insert(
                    enum_declaration.name.name.clone(),
                    EnumInfo {
                        constant,
                        members: enum_declaration
                            .members
                            .iter()
                            .map(|member| member.name.name.clone())
                            .collect(),
                    },
                );
            }
            StatementKind::Class(class) => {
                self.classes.insert(class.name.name.clone());
                self.runtime_values.insert(class.name.name.clone());
            }
            StatementKind::Interface(interface) => {
                let transparent = !shadowed_builtins.contains("Transparent")
                    && interface.annotations.iter().any(|annotation| {
                        simple_annotation_name(annotation) == Some("Transparent")
                    });
                self.interfaces.insert(
                    interface.name.name.clone(),
                    InterfaceInfo {
                        transparent,
                        type_parameters: interface.type_parameters.clone(),
                        extends: interface.extends.clone(),
                    },
                );
            }
            StatementKind::TypeAlias(type_alias) => {
                self.aliases.insert(
                    type_alias.name.name.clone(),
                    AliasInfo {
                        type_parameters: type_alias.type_parameters.clone(),
                        target: type_alias.type_node.clone(),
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
                    collect_binding_names(&declaration.pattern, &mut self.runtime_values);
                }
            }
            _ => {}
        }

        for child in statement_child_statements(statement) {
            self.collect_statement(child, shadowed_builtins);
        }
    }

    fn collect_import(&mut self, import: &ImportDeclaration) {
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

    fn has_local_declaration(&self, name: &str) -> bool {
        self.annotations.contains(name)
            || self.enums.contains_key(name)
            || self.classes.contains(name)
            || self.interfaces.contains_key(name)
            || self.aliases.contains_key(name)
            || self.namespaces.contains(name)
            || self.runtime_values.contains(name)
    }
}

fn collect_binding_names(pattern: &BindingPattern, names: &mut HashSet<String>) {
    match pattern {
        BindingPattern::Identifier(identifier) => {
            names.insert(identifier.name.clone());
        }
        BindingPattern::Array(array) => {
            for element in &array.elements {
                match element {
                    ArrayBindingElement::Binding { pattern, .. } => {
                        collect_binding_names(pattern, names);
                    }
                    ArrayBindingElement::Hole(_) => {}
                    ArrayBindingElement::Rest(rest) => {
                        collect_binding_names(&rest.pattern, names);
                    }
                }
            }
        }
    }
}

fn collect_rules(
    statements: &[Statement],
    shadowed_builtins: &HashSet<String>,
) -> HashMap<String, UserAnnotationRule> {
    let mut rules = HashMap::new();
    for statement in statements {
        collect_rules_from_statement(statement, shadowed_builtins, &mut rules);
    }
    rules
}

fn collect_rules_from_statement(
    statement: &Statement,
    shadowed_builtins: &HashSet<String>,
    rules: &mut HashMap<String, UserAnnotationRule>,
) {
    if let StatementKind::Annotation(annotation) = &statement.kind {
        let mut targets = None;
        let mut repeatable = false;
        for meta in &annotation.annotations {
            let Some(name) = simple_annotation_name(meta) else {
                continue;
            };
            if shadowed_builtins.contains(name) {
                continue;
            }
            match name {
                "Target" => {
                    let mut union = HashSet::new();
                    let mut valid = !meta.arguments.is_empty();
                    for argument in &meta.arguments {
                        let AnnotationArgument::Expression(expression) = argument else {
                            valid = false;
                            continue;
                        };
                        let Some(target_name) = annotation_target_value(expression) else {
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
                "Repeatable" => repeatable = true,
                _ => {}
            }
        }

        rules.insert(
            annotation.name.name.clone(),
            UserAnnotationRule {
                targets,
                repeatable,
                required_parameters: annotation.constructor.as_ref().map_or(0, |constructor| {
                    constructor
                        .parameters
                        .iter()
                        .filter(|parameter| {
                            !parameter.optional
                                && !parameter.is_rest
                                && parameter.default_value.is_none()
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
                            .map(|parameter| AnnotationParameterRule {
                                type_node: parameter.type_node.clone(),
                                is_rest: parameter.is_rest,
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            },
        );
    }
    for child in statement_child_statements(statement) {
        collect_rules_from_statement(child, shadowed_builtins, rules);
    }
}

struct AnnotationValidator<'a> {
    rules: &'a HashMap<String, UserAnnotationRule>,
    shadowed_builtins: &'a HashSet<String>,
    local_macro_names: &'a HashSet<String>,
    environment: &'a TypeEnvironment,
    diagnostics: Vec<Diagnostic>,
}

impl AnnotationValidator<'_> {
    fn error(&mut self, span: Span, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error(span, message));
    }

    fn error_with_code(&mut self, span: Span, code: &'static str, message: impl Into<String>) {
        self.diagnostics
            .push(Diagnostic::error_with_code(span, code, message));
    }

    fn check_statements(&mut self, statements: &[Statement]) {
        for statement in statements {
            self.check_statement(statement);
        }
    }

    fn check_statement(&mut self, statement: &Statement) {
        match &statement.kind {
            StatementKind::Import(import) => {
                self.check_import_annotations(&import.annotations);
            }
            StatementKind::Export(export) => {
                if let ExportKind::DefaultExpression(expression) = &export.kind {
                    self.check_expression(expression);
                }
            }
            StatementKind::Function(function) => {
                self.check_annotations(
                    Some(AnnotationTarget::FunctionDeclaration),
                    true,
                    &function.annotations,
                );
                self.check_parameters(
                    &function.parameters,
                    Some(AnnotationTarget::FunctionParameterDeclaration),
                );
            }
            StatementKind::Class(class) => {
                self.check_annotations(
                    Some(AnnotationTarget::ClassDeclaration),
                    false,
                    &class.annotations,
                );
                self.check_class_members(&class.members);
                if let Some(ClassHeritage::Expression(expression)) = &class.extends {
                    self.check_expression(expression);
                }
            }
            StatementKind::Enum(enum_declaration) => {
                self.check_annotations(
                    Some(AnnotationTarget::EnumDeclaration),
                    false,
                    &enum_declaration.annotations,
                );
                for member in &enum_declaration.members {
                    if let Some(initializer) = &member.initializer {
                        self.check_expression(initializer);
                    }
                }
            }
            StatementKind::Interface(interface) => {
                self.check_annotations(
                    Some(AnnotationTarget::InterfaceDeclaration),
                    false,
                    &interface.annotations,
                );
                self.check_interface_members(&interface.members);
            }
            StatementKind::TypeAlias(type_alias) => {
                self.check_annotations(None, false, &type_alias.annotations);
            }
            StatementKind::Namespace(namespace) => {
                self.check_annotations(None, false, &namespace.annotations);
            }
            StatementKind::Annotation(annotation) => {
                self.check_annotation_declaration(annotation);
            }
            StatementKind::Macro(macro_declaration) => {
                self.check_macro_declaration(macro_declaration);
            }
            StatementKind::DeclareGlobal(_)
            | StatementKind::Break(_)
            | StatementKind::Continue(_)
            | StatementKind::Empty => {}
            StatementKind::Variable(variable) => {
                for declaration in &variable.declarations {
                    if let Some(initializer) = &declaration.initializer {
                        self.check_expression(initializer);
                    }
                }
            }
            StatementKind::Return(return_statement) => {
                if let Some(argument) = &return_statement.argument {
                    self.check_expression(argument);
                }
            }
            StatementKind::If(if_statement) => {
                self.check_expression(&if_statement.condition);
            }
            StatementKind::While(while_statement) => {
                self.check_expression(&while_statement.condition);
            }
            StatementKind::DoWhile(do_while_statement) => {
                self.check_expression(&do_while_statement.condition);
            }
            StatementKind::For(for_statement) => {
                if let Some(initializer) = &for_statement.initializer {
                    match initializer {
                        ForInitializer::Variable(variable) => {
                            for declaration in &variable.declarations {
                                if let Some(initializer) = &declaration.initializer {
                                    self.check_expression(initializer);
                                }
                            }
                        }
                        ForInitializer::Expression(expression) => {
                            self.check_expression(expression);
                        }
                    }
                }
                if let Some(condition) = &for_statement.condition {
                    self.check_expression(condition);
                }
                if let Some(update) = &for_statement.update {
                    self.check_expression(update);
                }
            }
            StatementKind::ForIn(for_in_statement) => {
                self.check_for_each_binding(&for_in_statement.binding);
                self.check_expression(&for_in_statement.expression);
            }
            StatementKind::ForOf(for_of_statement) => {
                self.check_for_each_binding(&for_of_statement.binding);
                self.check_expression(&for_of_statement.expression);
            }
            StatementKind::Try(try_statement) => {
                for clause in &try_statement.catch_clauses {
                    if let Some(parameter) = &clause.parameter {
                        if let Some(guard) = &parameter.guard {
                            self.check_expression(guard);
                        }
                    }
                }
            }
            StatementKind::Using(using_statement) => {
                for declaration in &using_statement.declarations {
                    self.check_expression(&declaration.initializer);
                }
            }
            StatementKind::Block(_) => {}
            StatementKind::Expression(expression_statement) => {
                self.check_expression(&expression_statement.expression);
            }
        }

        for child in statement_child_statements(statement) {
            self.check_statement(child);
        }
    }

    fn check_for_each_binding(&mut self, binding: &ForEachBinding) {
        match binding {
            ForEachBinding::Variable(variable) => {
                for declaration in &variable.declarations {
                    if let Some(initializer) = &declaration.initializer {
                        self.check_expression(initializer);
                    }
                }
            }
            ForEachBinding::Expression(expression) => self.check_expression(expression),
        }
    }

    fn check_expression(&mut self, expression: &Expression) {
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
                        ArrayElement::Expression(expression) => self.check_expression(expression),
                        ArrayElement::Spread(spread) => self.check_expression(&spread.argument),
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner)
            | ExpressionKind::Unary { operand: inner, .. }
            | ExpressionKind::Update { operand: inner, .. }
            | ExpressionKind::Await(inner) => self.check_expression(inner),
            ExpressionKind::Binary { left, right, .. } => {
                self.check_expression(left);
                self.check_expression(right);
            }
            ExpressionKind::InstanceOf { value, .. } => self.check_expression(value),
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.check_expression(condition);
                self.check_expression(when_true);
                self.check_expression(when_false);
            }
            ExpressionKind::Assignment { target, value, .. } => {
                self.check_expression(target);
                self.check_expression(value);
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
                self.check_expression(callee);
                for argument in arguments {
                    match argument {
                        CallArgument::Expression(expression) => self.check_expression(expression),
                        CallArgument::Spread(spread) => self.check_expression(&spread.argument),
                    }
                }
                if let Some(closure) = trailing_closure {
                    self.check_arrow_function(closure);
                }
            }
            ExpressionKind::Member { object, .. } => self.check_expression(object),
            ExpressionKind::Index { object, index, .. } => {
                self.check_expression(object);
                self.check_expression(index);
            }
            ExpressionKind::Yield(yield_expression) => {
                if let Some(argument) = &yield_expression.argument {
                    self.check_expression(argument);
                }
            }
            ExpressionKind::Arrow(arrow) => self.check_arrow_function(arrow),
            ExpressionKind::Function(function) => {
                self.check_parameters(&function.parameters, None);
                self.check_statements(&function.body.statements);
            }
            ExpressionKind::Class(class) => {
                if let Some(ClassHeritage::Expression(expression)) = &class.extends {
                    self.check_expression(expression);
                }
                self.check_class_members(&class.members);
                self.check_class_expression_bodies(&class.members);
            }
            ExpressionKind::Import(import) => self.check_expression(&import.argument),
            ExpressionKind::As {
                expression: inner, ..
            } => self.check_expression(inner),
            ExpressionKind::Match(match_expression) => {
                self.check_expression(&match_expression.subject);
                for arm in &match_expression.arms {
                    if let Some(guard) = &arm.guard {
                        self.check_expression(guard);
                    }
                    match &arm.body {
                        MatchArmBody::Expression(expression) => self.check_expression(expression),
                        MatchArmBody::Block(block) => self.check_statements(&block.statements),
                    }
                }
            }
            ExpressionKind::Template(template) => {
                for expression in &template.expressions {
                    self.check_expression(expression);
                }
            }
            ExpressionKind::Quote(quote) => {
                for item in &quote.body.items {
                    if let QuoteItem::Interpolation(interpolation) = item {
                        self.check_expression(&interpolation.expression);
                    }
                }
            }
            ExpressionKind::Annotation(annotation) => {
                for argument in &annotation.arguments {
                    match argument {
                        AnnotationArgument::Expression(expression) => {
                            self.check_expression(expression)
                        }
                        AnnotationArgument::Spread(spread) => {
                            self.check_expression(&spread.argument)
                        }
                        AnnotationArgument::Type(_) => {}
                    }
                }
            }
        }
    }

    fn check_arrow_function(&mut self, arrow: &ArrowFunctionExpression) {
        self.check_parameters(&arrow.parameters, None);
        match &arrow.body {
            ArrowFunctionBody::Expression(expression) => self.check_expression(expression),
            ArrowFunctionBody::Block(block) => self.check_statements(&block.statements),
        }
    }

    fn check_class_expression_bodies(&mut self, members: &[ClassMember]) {
        for member in members {
            match &member.kind {
                ClassMemberKind::Method(method) => {
                    self.check_statements(&method.body.statements);
                }
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    if let Some(body) = &accessor.body {
                        self.check_statements(&body.statements);
                    }
                }
                ClassMemberKind::Constructor(constructor) => {
                    self.check_statements(&constructor.body.statements);
                }
                ClassMemberKind::StaticBlock(block) => {
                    self.check_statements(&block.body.statements);
                }
                ClassMemberKind::Field(_) | ClassMemberKind::IndexSignature(_) => {}
            }
        }
    }

    fn check_class_members(&mut self, members: &[ClassMember]) {
        for member in members {
            match &member.kind {
                ClassMemberKind::Field(field) => {
                    self.check_annotations(
                        Some(AnnotationTarget::ClassFieldDeclaration),
                        false,
                        &member.annotations,
                    );
                    if let Some(initializer) = &field.initializer {
                        self.check_expression(initializer);
                    }
                }
                ClassMemberKind::Method(method) => {
                    self.check_annotations(
                        Some(AnnotationTarget::ClassMethodDeclaration),
                        true,
                        &member.annotations,
                    );
                    self.check_parameters(
                        &method.parameters,
                        Some(AnnotationTarget::ClassMethodParameterDeclaration),
                    );
                }
                ClassMemberKind::Getter(accessor) => {
                    self.check_annotations(
                        Some(AnnotationTarget::ClassGetterDeclaration),
                        true,
                        &member.annotations,
                    );
                    self.check_parameters(&accessor.parameters, None);
                }
                ClassMemberKind::Setter(accessor) => {
                    self.check_annotations(
                        Some(AnnotationTarget::ClassSetterDeclaration),
                        true,
                        &member.annotations,
                    );
                    self.check_parameters(&accessor.parameters, None);
                }
                ClassMemberKind::Constructor(constructor) => {
                    self.check_annotations(None, true, &member.annotations);
                    self.check_parameters(&constructor.parameters, None);
                }
                ClassMemberKind::IndexSignature(_) | ClassMemberKind::StaticBlock(_) => {
                    self.check_annotations(None, false, &member.annotations);
                }
            }
        }
    }

    fn check_interface_members(&mut self, members: &[InterfaceMember]) {
        for member in members {
            match &member.kind {
                InterfaceMemberKind::Field(_) => {
                    self.check_annotations(
                        Some(AnnotationTarget::InterfaceFieldDeclaration),
                        false,
                        &member.annotations,
                    );
                }
                InterfaceMemberKind::Method(method) => {
                    self.check_annotations(
                        Some(AnnotationTarget::InterfaceMethodDeclaration),
                        true,
                        &member.annotations,
                    );
                    self.check_parameters(
                        &method.parameters,
                        Some(AnnotationTarget::InterfaceMethodParameterDeclaration),
                    );
                }
                InterfaceMemberKind::Getter(method) => {
                    self.check_annotations(
                        Some(AnnotationTarget::InterfaceGetterDeclaration),
                        true,
                        &member.annotations,
                    );
                    self.check_parameters(&method.parameters, None);
                }
                InterfaceMemberKind::Setter(method) => {
                    self.check_annotations(
                        Some(AnnotationTarget::InterfaceSetterDeclaration),
                        true,
                        &member.annotations,
                    );
                    self.check_parameters(&method.parameters, None);
                }
                InterfaceMemberKind::CallSignature(signature)
                | InterfaceMemberKind::ConstructSignature(signature) => {
                    self.check_annotations(None, true, &member.annotations);
                    self.check_parameters(&signature.parameters, None);
                }
                InterfaceMemberKind::Return(_) => {
                    self.check_annotations(None, false, &member.annotations);
                }
                InterfaceMemberKind::TypeAlias(type_alias) => {
                    self.check_annotations(None, false, &type_alias.annotations);
                }
                InterfaceMemberKind::IndexSignature(_) => {
                    self.check_annotations(None, false, &member.annotations);
                }
            }
        }
    }

    fn check_parameters(&mut self, parameters: &[Parameter], target: Option<AnnotationTarget>) {
        for parameter in parameters {
            self.check_annotations(target, false, &parameter.annotations);
            if let Some(default_value) = &parameter.default_value {
                self.check_expression(default_value);
            }
        }
    }

    fn check_annotation_declaration(&mut self, declaration: &AnnotationDeclaration) {
        let mut meta_counts: HashMap<&str, usize> = HashMap::new();
        for annotation in &declaration.annotations {
            let Some(name) = simple_annotation_name(annotation) else {
                self.error(
                    annotation.span,
                    "annotation declarations may only use unqualified built-in meta-annotations",
                );
                continue;
            };
            if self.shadowed_builtins.contains(name) || self.rules.contains_key(name) {
                self.error(
                    annotation.span,
                    "ordinary user annotations cannot decorate annotation declarations",
                );
                continue;
            }
            if !META_ANNOTATIONS.contains(&name) {
                self.error(
                    annotation.span,
                    "annotation declarations may only use built-in meta-annotations",
                );
                continue;
            }
            if name == "Target" {
                self.validate_target_meta_arguments(annotation);
            } else {
                let count = meta_counts.entry(name).or_insert(0);
                *count += 1;
                if *count > 1 {
                    self.error(
                        annotation.span,
                        format!("built-in meta-annotation `@{name}` is not repeatable"),
                    );
                }
            }
            match name {
                "Retention" => self.validate_retention_meta_arguments(annotation),
                "Repeatable" | "Inherited" if !annotation.arguments.is_empty() => {
                    self.error(
                        annotation.span,
                        format!("`@{name}` does not accept arguments"),
                    );
                }
                _ => {}
            }
        }
        if let Some(constructor) = &declaration.constructor {
            if !constructor.body.statements.is_empty() {
                self.error_with_code(
                    constructor.body.span,
                    ANNOTATION_CONSTRUCTOR_CODE,
                    "annotation constructors must have an empty body",
                );
            }
            for parameter in &constructor.parameters {
                if !parameter
                    .modifiers
                    .iter()
                    .all(|modifier| annotation_parameter_modifier_is_allowed(*modifier))
                {
                    self.error_with_code(
                        parameter.span,
                        ANNOTATION_CONSTRUCTOR_CODE,
                        "annotation constructor parameters only allow parameter-property modifiers",
                    );
                }
                let Some(type_node) = &parameter.type_node else {
                    self.error_with_code(
                        parameter.span,
                        ANNOTATION_PARAMETER_TYPE_CODE,
                        "annotation constructor parameters must declare an explicit compile-time type",
                    );
                    continue;
                };
                if !self.annotation_parameter_type_is_allowed(
                    type_node,
                    &HashMap::new(),
                    &mut HashSet::new(),
                ) {
                    self.error_with_code(
                        type_node.span,
                        ANNOTATION_PARAMETER_TYPE_CODE,
                        "annotation constructor parameter types must be Number, String, Boolean, BigInt, null, undefined, a literal, a constant enum, a transparent type, an array, a tuple, or a nested annotation",
                    );
                }
                if let Some(default_value) = &parameter.default_value {
                    self.validate_annotation_default(default_value, type_node);
                }
            }
            self.check_parameters(&constructor.parameters, None);
        }
    }

    fn check_macro_declaration(&mut self, declaration: &MacroDeclaration) {
        self.check_macro_annotations(&declaration.annotations);
        self.check_parameters(&declaration.parameters, None);

        let constraints: HashMap<String, Option<TypeNode>> = declaration
            .type_parameters
            .iter()
            .map(|parameter| (parameter.name.name.clone(), parameter.constraint.clone()))
            .collect();

        match declaration.parameters.first() {
            None => {
                self.error_with_code(
                    declaration.name.span,
                    MACRO_TARGET_TYPE_CODE,
                    "macro declarations require a first parameter whose type is a std/ast AST node",
                );
            }
            Some(parameter) => {
                let Some(type_node) = &parameter.type_node else {
                    self.error_with_code(
                        parameter.span,
                        MACRO_TARGET_TYPE_CODE,
                        "the first macro parameter must declare an AST node type",
                    );
                    self.validate_macro_return_type(declaration, &constraints);
                    return;
                };
                if !self.macro_target_type_is_valid(
                    type_node,
                    &constraints,
                    &HashMap::new(),
                    &mut HashSet::new(),
                ) {
                    self.error_with_code(
                        type_node.span,
                        MACRO_TARGET_TYPE_CODE,
                        "the first macro parameter must be a std/ast AST node type such as ClassDeclaration, ImportDeclaration, or TypeNode",
                    );
                }
            }
        }

        self.validate_macro_return_type(declaration, &constraints);
    }

    fn validate_macro_return_type(
        &mut self,
        declaration: &MacroDeclaration,
        constraints: &HashMap<String, Option<TypeNode>>,
    ) {
        let Some(return_type) = &declaration.return_type else {
            self.error_with_code(
                declaration.span,
                MACRO_RETURN_TYPE_CODE,
                "macro declarations must declare an AST node, AST node sequence, or void return type",
            );
            return;
        };
        if !self.macro_return_type_is_valid(
            return_type,
            constraints,
            &HashMap::new(),
            &mut HashSet::new(),
        ) {
            self.error_with_code(
                return_type.span,
                MACRO_RETURN_TYPE_CODE,
                "macro return types must be an AST node, an AST node sequence, or void",
            );
        }
    }

    fn annotation_parameter_type_is_allowed(
        &self,
        type_node: &TypeNode,
        substitutions: &HashMap<String, TypeNode>,
        seen: &mut HashSet<String>,
    ) -> bool {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                if let Some(substituted) = substitutions.get(&name.name) {
                    let key = format!("annotation-substitution:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let allowed =
                        self.annotation_parameter_type_is_allowed(substituted, substitutions, seen);
                    seen.remove(&key);
                    return allowed;
                }
                if self.environment.annotations.contains(&name.name) {
                    return true;
                }
                if let Some(enum_info) = self.environment.enums.get(&name.name) {
                    return enum_info.constant;
                }
                if let Some(alias) = self.environment.aliases.get(&name.name) {
                    let key = format!("annotation-alias:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let merged = self.merge_type_parameter_substitutions(
                        &alias.type_parameters,
                        arguments,
                        substitutions,
                    );
                    let allowed =
                        self.annotation_parameter_type_is_allowed(&alias.target, &merged, seen);
                    seen.remove(&key);
                    return allowed;
                }
                if self.environment.classes.contains(&name.name) {
                    return false;
                }
                if let Some(interface) = self.environment.interfaces.get(&name.name) {
                    return self.annotation_transparent_interface_is_allowed(
                        interface,
                        arguments,
                        substitutions,
                        seen,
                    );
                }

                let imported = self.environment.imports.get(&name.name);
                let canonical =
                    imported.map_or(name.name.as_str(), |imported| imported.canonical.as_str());
                if imported.is_some_and(|imported| imported.module == "std/ast") {
                    return false;
                }
                if is_allowed_annotation_primitive(canonical) {
                    return arguments.is_empty();
                }
                if is_array_type_name(canonical) {
                    return arguments.len() == 1
                        && self.annotation_parameter_type_is_allowed(
                            &arguments[0],
                            substitutions,
                            seen,
                        );
                }
                if is_builtin_constant_enum(canonical) {
                    return true;
                }
                if self.annotation_type_name_is_known_invalid(canonical) {
                    return false;
                }
                if imported.is_some_and(|imported| imported.module.starts_with("std")) {
                    return false;
                }
                true
            }
            TypeNodeKind::Qualified { name, arguments } => {
                let Some(last) = name.segments.last() else {
                    return true;
                };
                let Some(first) = name.segments.first() else {
                    return true;
                };
                if self.environment.ast_namespaces.contains(&first.name) {
                    return false;
                }
                if is_ast_node_name(&last.name) {
                    return false;
                }
                if is_allowed_annotation_primitive(&last.name) {
                    return arguments.is_empty();
                }
                if is_array_type_name(&last.name) {
                    return arguments.len() == 1
                        && self.annotation_parameter_type_is_allowed(
                            &arguments[0],
                            substitutions,
                            seen,
                        );
                }
                if is_builtin_constant_enum(&last.name) {
                    return true;
                }
                if self.annotation_type_name_is_known_invalid(&last.name) {
                    return false;
                }
                true
            }
            TypeNodeKind::Array(inner)
            | TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => {
                self.annotation_parameter_type_is_allowed(inner, substitutions, seen)
            }
            TypeNodeKind::Tuple(elements) => elements.iter().all(|element| {
                self.annotation_parameter_type_is_allowed(element, substitutions, seen)
            }),
            TypeNodeKind::NamedTupleElement { type_node, .. } => {
                self.annotation_parameter_type_is_allowed(type_node, substitutions, seen)
            }
            TypeNodeKind::Literal(_) => true,
            _ => false,
        }
    }

    fn annotation_transparent_interface_is_allowed(
        &self,
        interface: &InterfaceInfo,
        arguments: &[TypeNode],
        substitutions: &HashMap<String, TypeNode>,
        seen: &mut HashSet<String>,
    ) -> bool {
        if !interface.transparent {
            return false;
        }
        if interface.extends.is_empty() {
            return true;
        }
        let key = format!("annotation-transparent:{:?}", interface.type_parameters);
        if !seen.insert(key.clone()) {
            return true;
        }
        let merged = self.merge_type_parameter_substitutions(
            &interface.type_parameters,
            arguments,
            substitutions,
        );
        let allowed = interface
            .extends
            .iter()
            .all(|extended| self.annotation_parameter_type_is_allowed(extended, &merged, seen));
        seen.remove(&key);
        allowed
    }

    fn macro_target_type_is_valid(
        &self,
        type_node: &TypeNode,
        constraints: &HashMap<String, Option<TypeNode>>,
        substitutions: &HashMap<String, TypeNode>,
        seen: &mut HashSet<String>,
    ) -> bool {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                if let Some(substituted) = substitutions.get(&name.name) {
                    let key = format!("macro-substitution:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let valid = self.macro_target_type_is_valid(
                        substituted,
                        constraints,
                        substitutions,
                        seen,
                    );
                    seen.remove(&key);
                    return valid;
                }
                if constraints.contains_key(&name.name) {
                    let key = format!("macro-constraint:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let valid = constraints
                        .get(&name.name)
                        .and_then(|constraint| constraint.as_ref())
                        .is_some_and(|constraint| {
                            self.macro_target_type_is_valid(
                                constraint,
                                constraints,
                                substitutions,
                                seen,
                            )
                        });
                    seen.remove(&key);
                    return valid;
                }
                if let Some(alias) = self.environment.aliases.get(&name.name) {
                    let key = format!("macro-alias:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let merged = self.merge_type_parameter_substitutions(
                        &alias.type_parameters,
                        arguments,
                        substitutions,
                    );
                    let valid =
                        self.macro_target_type_is_valid(&alias.target, constraints, &merged, seen);
                    seen.remove(&key);
                    return valid;
                }
                let imported = self.environment.imports.get(&name.name);
                if let Some(imported) = imported {
                    if imported.module == "std/ast" {
                        return is_ast_node_name(&imported.canonical);
                    }
                    return false;
                }
                if self.environment.has_local_declaration(&name.name) {
                    return false;
                }
                if is_ast_node_name(&name.name) {
                    return true;
                }
                if self.environment.classes.contains(&name.name)
                    || self.environment.enums.contains_key(&name.name)
                    || self.environment.annotations.contains(&name.name)
                    || self.environment.interfaces.contains_key(&name.name)
                {
                    return false;
                }
                if self.macro_type_name_is_known_invalid(&name.name) {
                    return false;
                }
                true
            }
            TypeNodeKind::Qualified { name, .. } => {
                let Some(last) = name.segments.last() else {
                    return true;
                };
                let Some(first) = name.segments.first() else {
                    return true;
                };
                if self.environment.has_local_declaration(&first.name) {
                    return false;
                }
                if self.environment.ast_namespaces.contains(&first.name) {
                    return is_ast_node_name(&last.name);
                }
                if self.environment.imports.contains_key(&first.name) {
                    return false;
                }
                if is_ast_node_name(&last.name) {
                    return true;
                }
                if self.macro_type_name_is_known_invalid(&last.name) {
                    return false;
                }
                true
            }
            TypeNodeKind::Parenthesized(inner) => {
                self.macro_target_type_is_valid(inner, constraints, substitutions, seen)
            }
            _ => false,
        }
    }

    fn macro_return_type_is_valid(
        &self,
        type_node: &TypeNode,
        constraints: &HashMap<String, Option<TypeNode>>,
        substitutions: &HashMap<String, TypeNode>,
        seen: &mut HashSet<String>,
    ) -> bool {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                if let Some(substituted) = substitutions.get(&name.name) {
                    let key = format!("macro-return-substitution:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let valid = self.macro_return_type_is_valid(
                        substituted,
                        constraints,
                        substitutions,
                        seen,
                    );
                    seen.remove(&key);
                    return valid;
                }
                if constraints.contains_key(&name.name) {
                    let key = format!("macro-return-constraint:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let valid = constraints
                        .get(&name.name)
                        .and_then(|constraint| constraint.as_ref())
                        .is_some_and(|constraint| {
                            self.macro_return_type_is_valid(
                                constraint,
                                constraints,
                                substitutions,
                                seen,
                            )
                        });
                    seen.remove(&key);
                    return valid;
                }
                if let Some(alias) = self.environment.aliases.get(&name.name) {
                    let key = format!("macro-return-alias:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let merged = self.merge_type_parameter_substitutions(
                        &alias.type_parameters,
                        arguments,
                        substitutions,
                    );
                    let valid =
                        self.macro_return_type_is_valid(&alias.target, constraints, &merged, seen);
                    seen.remove(&key);
                    return valid;
                }
                let imported = self.environment.imports.get(&name.name);
                let canonical =
                    imported.map_or(name.name.as_str(), |imported| imported.canonical.as_str());
                if canonical == "void" && arguments.is_empty() {
                    return true;
                }
                if let Some(imported) = imported {
                    if imported.module == "std/ast" {
                        return is_ast_node_name(&imported.canonical);
                    }
                    return false;
                }
                if self.environment.has_local_declaration(&name.name) {
                    return false;
                }
                if is_array_type_name(canonical) {
                    return arguments.len() == 1
                        && self.macro_target_type_is_valid(
                            &arguments[0],
                            constraints,
                            substitutions,
                            seen,
                        );
                }
                if canonical == "Union" {
                    return arguments.len() >= 2
                        && arguments.iter().all(|argument| {
                            self.macro_return_type_is_valid(
                                argument,
                                constraints,
                                substitutions,
                                seen,
                            )
                        });
                }
                if is_ast_node_name(&name.name) {
                    return true;
                }
                if self.environment.classes.contains(&name.name)
                    || self.environment.enums.contains_key(&name.name)
                    || self.environment.annotations.contains(&name.name)
                    || self.environment.interfaces.contains_key(&name.name)
                {
                    return false;
                }
                if self.macro_type_name_is_known_invalid(canonical) {
                    return false;
                }
                true
            }
            TypeNodeKind::Qualified { name, .. } => {
                let Some(last) = name.segments.last() else {
                    return true;
                };
                let Some(first) = name.segments.first() else {
                    return true;
                };
                if self.environment.has_local_declaration(&first.name) {
                    return false;
                }
                if self.environment.ast_namespaces.contains(&first.name) {
                    return is_ast_node_name(&last.name);
                }
                if self.environment.imports.contains_key(&first.name) {
                    return false;
                }
                if is_ast_node_name(&last.name) {
                    return true;
                }
                if self.macro_type_name_is_known_invalid(&last.name) {
                    return false;
                }
                true
            }
            TypeNodeKind::Array(inner) => {
                self.macro_target_type_is_valid(inner, constraints, substitutions, seen)
            }
            TypeNodeKind::Tuple(elements) => elements.iter().all(|element| {
                self.macro_return_sequence_element_is_valid(
                    element,
                    constraints,
                    substitutions,
                    seen,
                )
            }),
            TypeNodeKind::Readonly(inner) | TypeNodeKind::Parenthesized(inner) => {
                self.macro_return_type_is_valid(inner, constraints, substitutions, seen)
            }
            _ => false,
        }
    }

    fn macro_return_sequence_element_is_valid(
        &self,
        type_node: &TypeNode,
        constraints: &HashMap<String, Option<TypeNode>>,
        substitutions: &HashMap<String, TypeNode>,
        seen: &mut HashSet<String>,
    ) -> bool {
        match &type_node.kind {
            TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => {
                self.macro_return_sequence_element_is_valid(inner, constraints, substitutions, seen)
            }
            TypeNodeKind::NamedTupleElement { type_node, .. } => self
                .macro_return_sequence_element_is_valid(
                    type_node,
                    constraints,
                    substitutions,
                    seen,
                ),
            _ => self.macro_target_type_is_valid(type_node, constraints, substitutions, seen),
        }
    }

    fn merge_type_parameter_substitutions(
        &self,
        parameters: &[TypeParameter],
        arguments: &[TypeNode],
        outer: &HashMap<String, TypeNode>,
    ) -> HashMap<String, TypeNode> {
        let mut merged = outer.clone();
        for (index, parameter) in parameters.iter().enumerate() {
            if let Some(argument) = arguments.get(index) {
                merged.insert(parameter.name.name.clone(), argument.clone());
            } else if let Some(default) = &parameter.default {
                merged.insert(parameter.name.name.clone(), default.clone());
            }
        }
        merged
    }

    fn annotation_type_name_is_known_invalid(&self, name: &str) -> bool {
        matches!(
            name,
            "Symbol"
                | "unknown"
                | "void"
                | "never"
                | "Object"
                | "Promise"
                | "Function"
                | "Number"
                | "String"
                | "Boolean"
                | "BigInt"
                | "null"
                | "undefined"
        ) || is_ast_node_name(name)
            || stdlib::is_constructor(name)
            || is_known_std_non_ast_type(name)
            || self.environment.classes.contains(name)
            || self.environment.interfaces.contains_key(name)
            || self.environment.annotations.contains(name)
    }

    fn macro_type_name_is_known_invalid(&self, name: &str) -> bool {
        matches!(
            name,
            "Number"
                | "String"
                | "Boolean"
                | "BigInt"
                | "Symbol"
                | "unknown"
                | "void"
                | "never"
                | "null"
                | "undefined"
                | "Object"
                | "Promise"
                | "Function"
                | "Array"
                | "ReadonlyArray"
        ) || stdlib::is_constructor(name)
            || is_builtin_constant_enum(name)
            || is_known_std_non_ast_type(name)
            || self.environment.classes.contains(name)
            || self.environment.enums.contains_key(name)
            || self.environment.annotations.contains(name)
            || self.environment.interfaces.contains_key(name)
    }

    fn validate_retention_meta_arguments(&mut self, annotation: &Annotation) {
        if annotation.arguments.len() != 1 {
            self.error(
                annotation.span,
                "`@Retention` requires exactly one retention policy",
            );
            return;
        }
        let expression = match &annotation.arguments[0] {
            AnnotationArgument::Expression(expression) => expression,
            AnnotationArgument::Type(type_node) => {
                self.error(
                    type_node.span,
                    "`@Retention` requires a retention-policy enum value",
                );
                return;
            }
            AnnotationArgument::Spread(spread) => {
                self.error(
                    spread.span,
                    "`@Retention` requires a retention-policy enum value",
                );
                return;
            }
        };
        let valid = matches!(
            &expression.kind,
            ExpressionKind::Member { object, property, .. }
                if matches!(
                    &object.kind,
                    ExpressionKind::Identifier(identifier)
                        if identifier.name == "RetentionPolicy"
                ) && matches!(property.name.as_str(), "Source" | "Binary" | "Runtime")
        );
        if !valid {
            self.error(
                expression.span,
                "`@Retention` requires RetentionPolicy.Source, RetentionPolicy.Binary, or RetentionPolicy.Runtime",
            );
        }
    }

    fn validate_target_meta_arguments(&mut self, annotation: &Annotation) {
        if annotation.arguments.is_empty() {
            self.error(
                annotation.span,
                "`@Target` requires at least one annotation target",
            );
            return;
        }
        for argument in &annotation.arguments {
            let AnnotationArgument::Expression(expression) = argument else {
                self.error(
                    annotation.span,
                    "`@Target` arguments must be annotation-target enum values",
                );
                continue;
            };
            let Some(target) = annotation_target_value(expression) else {
                self.error(
                    expression.span,
                    "`@Target` arguments must be annotation-target enum values",
                );
                continue;
            };
            if AnnotationTarget::from_name(target).is_none() {
                self.error(
                    expression.span,
                    format!("unknown annotation target `{target}`"),
                );
            }
        }
    }

    fn check_annotations(
        &mut self,
        target: Option<AnnotationTarget>,
        _throws_allowed: bool,
        annotations: &[Annotation],
    ) {
        self.check_annotations_impl(target, annotations);
    }

    fn check_import_annotations(&mut self, annotations: &[Annotation]) {
        for annotation in annotations {
            let Some(name) = simple_annotation_name(annotation) else {
                continue;
            };
            if self.local_macro_names.contains(name) {
                continue;
            }
            if self.rules.contains_key(name) {
                self.error(
                    annotation.span,
                    format!(
                        "ordinary annotation `@{name}` cannot modify an import; only macros may do so"
                    ),
                );
                continue;
            }
            if is_removed_builtin_annotation(name) {
                let message = if name == "MacroPhase" {
                    "`@MacroPhase` is removed; macros use one unified scheduling model"
                } else if name == "Throws" {
                    "`@Throws` is removed; express recoverable errors with `Promise<T, E>`"
                } else {
                    "operator annotations are removed; import macros are the only supported import modifiers"
                };
                self.diagnostics.push(Diagnostic::error_with_code(
                    annotation.span,
                    "removed-annotation",
                    message,
                ));
                continue;
            }
            if matches!(name, "Target" | "Retention" | "Repeatable" | "Inherited") {
                self.error(
                    annotation.span,
                    format!("built-in meta-annotation `@{name}` cannot modify an import"),
                );
                continue;
            }
            if name == "Transparent" {
                self.error(
                    annotation.span,
                    "`@Transparent` is only allowed on interface declarations",
                );
                continue;
            }
            if matches!(name, "Evaluation" | "Platform" | "Architecture") {
                self.validate_conditional_macro_arguments(annotation, name);
            }
        }
    }

    fn check_macro_annotations(&mut self, annotations: &[Annotation]) {
        self.check_annotations_impl(None, annotations);
    }

    fn check_annotations_impl(
        &mut self,
        target: Option<AnnotationTarget>,
        annotations: &[Annotation],
    ) {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for annotation in annotations {
            let Some(name) = simple_annotation_name(annotation) else {
                continue;
            };

            if let Some(rule) = self.rules.get(name).cloned() {
                if let Some(target) = target {
                    if rule
                        .targets
                        .as_ref()
                        .is_some_and(|targets| !targets.contains(&target))
                    {
                        self.error(
                            annotation.span,
                            format!(
                                "annotation `@{name}` is not allowed on a {}",
                                target.description()
                            ),
                        );
                    }
                } else {
                    self.error(
                        annotation.span,
                        format!("annotation `@{name}` is not allowed in this position"),
                    );
                }

                let count = counts.entry(name).or_insert(0);
                *count += 1;
                if *count > 1 && !rule.repeatable {
                    self.error(
                        annotation.span,
                        format!("annotation `@{name}` is not repeatable"),
                    );
                }
                self.validate_annotation_call(annotation, &rule);
                continue;
            }

            if self.shadowed_builtins.contains(name) {
                continue;
            }
            if is_removed_builtin_annotation(name) {
                let message = match name {
                    "Throws" => "`@Throws` is removed; express recoverable errors with `Promise<T, E>` and automatic rejection propagation"
                        .to_owned(),
                    "MacroPhase" => {
                        "`@MacroPhase` is removed; macros use one unified scheduling model".to_owned()
                    }
                    _ => format!(
                        "`@{name}` is removed; use the standard operator interfaces without operator macros or custom precedence"
                    ),
                };
                self.diagnostics.push(Diagnostic::error_with_code(
                    annotation.span,
                    "removed-annotation",
                    message,
                ));
                continue;
            }
            if !is_builtin_annotation(name) || name == "Transparent" {
                continue;
            }
            if META_ANNOTATIONS.contains(&name) {
                self.error(
                    annotation.span,
                    format!("built-in meta-annotation `@{name}` is only allowed on annotation declarations"),
                );
            } else if matches!(name, "Evaluation" | "Platform" | "Architecture") {
                self.validate_conditional_macro_arguments(annotation, name);
            }
        }
    }

    fn validate_conditional_macro_arguments(&mut self, annotation: &Annotation, name: &str) {
        if annotation.arguments.is_empty() {
            self.error(
                annotation.span,
                format!("`@{name}` requires at least one target value"),
            );
            return;
        }

        let (enum_name, allowed) = match name {
            "Evaluation" => ("EvaluationTarget", &["CompileTime", "Runtime"][..]),
            "Platform" => (
                "PlatformTarget",
                &[
                    "Windows",
                    "MacOS",
                    "Linux",
                    "Android",
                    "IOS",
                    "HarmonyOS",
                    "OpenHarmony",
                    "FreeBSD",
                ][..],
            ),
            _ => (
                "ArchitectureTarget",
                &["X64", "ARM64", "X86", "ARM", "RISCV64", "WASM32", "WASM64"][..],
            ),
        };

        for argument in &annotation.arguments {
            let expression = match argument {
                AnnotationArgument::Expression(expression) => expression,
                AnnotationArgument::Type(type_node) => {
                    self.error(
                        type_node.span,
                        format!("`@{name}` arguments must be `{enum_name}` enum values"),
                    );
                    continue;
                }
                AnnotationArgument::Spread(spread) => {
                    self.error(
                        spread.span,
                        format!("`@{name}` arguments must be `{enum_name}` enum values"),
                    );
                    continue;
                }
            };
            let valid = matches!(
                &expression.kind,
                ExpressionKind::Member { object, property, .. }
                    if matches!(
                        &object.kind,
                        ExpressionKind::Identifier(identifier)
                            if identifier.name == enum_name
                    ) && allowed.contains(&property.name.as_str())
            );
            if !valid {
                self.error(
                    expression.span,
                    format!("`@{name}` arguments must be `{enum_name}` enum values"),
                );
            }
        }
    }

    fn validate_annotation_default(&mut self, expression: &Expression, type_node: &TypeNode) {
        match self.evaluate_constant(expression) {
            Ok(value) => {
                if !self.constant_matches_type(
                    &value,
                    type_node,
                    &HashMap::new(),
                    &mut HashSet::new(),
                ) {
                    self.error_with_code(
                        expression.span,
                        ANNOTATION_PARAMETER_TYPE_CODE,
                        format!(
                            "annotation default value type `{}` is not assignable to parameter type `{}`",
                            value.category(),
                            annotation_type_display(type_node)
                        ),
                    );
                }
            }
            Err(error) => self.report_constant_error(error),
        }
    }

    fn validate_annotation_call(&mut self, annotation: &Annotation, rule: &UserAnnotationRule) {
        if let Err(error) = self.evaluate_annotation_call_with_rule(annotation, rule) {
            self.report_constant_error(error);
        }
    }

    fn report_constant_error(&mut self, error: ConstantEvaluationError) {
        self.error_with_code(error.span, ANNOTATION_PARAMETER_TYPE_CODE, error.message);
    }

    fn evaluate_annotation_call_with_rule(
        &self,
        annotation: &Annotation,
        rule: &UserAnnotationRule,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        let name = simple_annotation_name(annotation).ok_or_else(|| {
            ConstantEvaluationError::new(
                annotation.span,
                "annotation values must use a locally declared annotation",
            )
        })?;
        let arguments = self.evaluate_annotation_arguments(annotation)?;
        if arguments.len() < rule.required_parameters
            || rule
                .maximum_parameters
                .is_some_and(|maximum| arguments.len() > maximum)
        {
            return Err(ConstantEvaluationError::new(
                annotation.span,
                format!(
                    "annotation `@{name}` received {} argument(s), which does not match its constructor parameters",
                    arguments.len()
                ),
            ));
        }

        let mut argument_index = 0usize;
        for parameter in &rule.parameters {
            let type_node = parameter.type_node.as_ref().ok_or_else(|| {
                ConstantEvaluationError::new(
                    annotation.span,
                    "annotation constructor parameters must declare a compile-time type",
                )
            })?;
            if parameter.is_rest {
                let element_type = match &type_node.kind {
                    TypeNodeKind::Array(inner)
                    | TypeNodeKind::Readonly(inner)
                    | TypeNodeKind::Rest(inner) => inner.as_ref(),
                    _ => type_node,
                };
                for argument in &arguments[argument_index..] {
                    if !self.constant_matches_type(
                        &argument.value,
                        element_type,
                        &HashMap::new(),
                        &mut HashSet::new(),
                    ) {
                        return Err(ConstantEvaluationError::new(
                            argument.span,
                            format!(
                                "annotation argument type `{}` is not assignable to rest parameter type `{}`",
                                argument.value.category(),
                                annotation_type_display(element_type)
                            ),
                        ));
                    }
                }
                argument_index = arguments.len();
                continue;
            }

            let Some(argument) = arguments.get(argument_index) else {
                break;
            };
            if !self.constant_matches_type(
                &argument.value,
                type_node,
                &HashMap::new(),
                &mut HashSet::new(),
            ) {
                return Err(ConstantEvaluationError::new(
                    argument.span,
                    format!(
                        "annotation argument type `{}` is not assignable to parameter type `{}`",
                        argument.value.category(),
                        annotation_type_display(type_node)
                    ),
                ));
            }
            argument_index += 1;
        }

        Ok(ConstantValue::Annotation {
            name: name.to_owned(),
            arguments: arguments
                .into_iter()
                .map(|argument| argument.value)
                .collect(),
        })
    }

    fn evaluate_annotation_arguments(
        &self,
        annotation: &Annotation,
    ) -> Result<Vec<EvaluatedConstant>, ConstantEvaluationError> {
        let mut values = Vec::new();
        for argument in &annotation.arguments {
            match argument {
                AnnotationArgument::Type(type_node) => {
                    return Err(ConstantEvaluationError::new(
                        type_node.span,
                        "ordinary annotations cannot accept type-syntax arguments",
                    ));
                }
                AnnotationArgument::Expression(expression) => {
                    values.push(EvaluatedConstant {
                        span: expression.span,
                        value: self.evaluate_constant(expression)?,
                    });
                }
                AnnotationArgument::Spread(spread) => {
                    let value = self.evaluate_constant(&spread.argument)?;
                    let ConstantValue::Array(elements) = value else {
                        return Err(ConstantEvaluationError::new(
                            spread.span,
                            "annotation spread arguments must be compile-time constant arrays",
                        ));
                    };
                    values.extend(elements.into_iter().map(|value| EvaluatedConstant {
                        span: spread.span,
                        value,
                    }));
                }
            }
        }
        Ok(values)
    }

    fn evaluate_constant(
        &self,
        expression: &Expression,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        match &expression.kind {
            ExpressionKind::NumberLiteral(text) => parse_number_literal(text)
                .filter(|value| value.is_finite())
                .map(ConstantValue::Number)
                .ok_or_else(|| {
                    ConstantEvaluationError::new(
                        expression.span,
                        "annotation number literal is not a finite constant",
                    )
                }),
            ExpressionKind::BigIntLiteral(text) => parse_bigint_literal(text)
                .map(ConstantValue::BigInt)
                .ok_or_else(|| {
                    ConstantEvaluationError::new(
                        expression.span,
                        "annotation BigInt literal is outside the supported constant range",
                    )
                }),
            ExpressionKind::StringLiteral(string) => {
                Ok(ConstantValue::String(string.value.clone()))
            }
            ExpressionKind::BooleanLiteral(value) => Ok(ConstantValue::Boolean(*value)),
            ExpressionKind::NullLiteral => Ok(ConstantValue::Null),
            ExpressionKind::UndefinedLiteral => Ok(ConstantValue::Undefined),
            ExpressionKind::Parenthesized(inner)
            | ExpressionKind::As {
                expression: inner, ..
            } => self.evaluate_constant(inner),
            ExpressionKind::ArrayLiteral(elements) => {
                let mut values = Vec::with_capacity(elements.len());
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            values.push(self.evaluate_constant(expression)?);
                        }
                        ArrayElement::Spread(spread) => {
                            let value = self.evaluate_constant(&spread.argument)?;
                            let ConstantValue::Array(elements) = value else {
                                return Err(ConstantEvaluationError::new(
                                    spread.span,
                                    "annotation array spreads must be compile-time constant arrays",
                                ));
                            };
                            values.extend(elements);
                        }
                        ArrayElement::Hole => values.push(ConstantValue::Undefined),
                    }
                }
                Ok(ConstantValue::Array(values))
            }
            ExpressionKind::Unary { operator, operand } => {
                let value = self.evaluate_constant(operand)?;
                self.evaluate_unary(*operator, value, expression.span)
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => self.evaluate_binary(*operator, left, right, expression.span),
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                let condition = self.evaluate_constant(condition)?;
                if constant_is_truthy(&condition) {
                    self.evaluate_constant(when_true)
                } else {
                    self.evaluate_constant(when_false)
                }
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                optional,
            } => self.evaluate_conversion_call(
                callee,
                type_arguments,
                arguments,
                trailing_closure.as_deref(),
                *optional,
                expression.span,
            ),
            ExpressionKind::Member {
                object, property, ..
            } => self.evaluate_constant_member(object, property, expression.span),
            ExpressionKind::Index {
                object,
                index,
                optional,
            } => {
                if *optional {
                    return Err(ConstantEvaluationError::new(
                        expression.span,
                        "annotation constant values cannot use optional indexing",
                    ));
                }
                let object = self.evaluate_constant(object)?;
                let index = self.evaluate_constant(index)?;
                evaluate_constant_index(&object, &index, expression.span)
            }
            ExpressionKind::Template(template) => self.evaluate_template(template),
            ExpressionKind::Annotation(annotation) => {
                let Some(name) = simple_annotation_name(annotation) else {
                    return Err(ConstantEvaluationError::new(
                        annotation.span,
                        "nested annotation values must name a locally declared annotation",
                    ));
                };
                let Some(rule) = self.rules.get(name) else {
                    return Err(ConstantEvaluationError::new(
                        annotation.span,
                        format!("unknown nested annotation `@{name}`"),
                    ));
                };
                self.evaluate_annotation_call_with_rule(annotation, rule)
            }
            ExpressionKind::Identifier(identifier) => Err(ConstantEvaluationError::new(
                expression.span,
                if identifier.name == "Symbol" {
                    "annotation values cannot contain Symbol values".to_owned()
                } else {
                    "annotation values must be compile-time constants; runtime variables and function values are not allowed".to_owned()
                },
            )),
            ExpressionKind::Arrow(_) | ExpressionKind::Function(_) | ExpressionKind::Class(_) => {
                Err(ConstantEvaluationError::new(
                    expression.span,
                    "annotation values cannot contain functions, closures, or class values",
                ))
            }
            ExpressionKind::New { .. } => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot contain class instances",
            )),
            ExpressionKind::Await(_) => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot contain asynchronous expressions",
            )),
            ExpressionKind::Yield(_) => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot contain yield expressions",
            )),
            ExpressionKind::Import(_) => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot contain dynamic imports or Promise values",
            )),
            ExpressionKind::Update { .. } | ExpressionKind::Assignment { .. } => {
                Err(ConstantEvaluationError::new(
                    expression.span,
                    "annotation values cannot contain assignments or update expressions",
                ))
            }
            ExpressionKind::InstanceOf { .. } => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot depend on runtime `instanceof` checks",
            )),
            ExpressionKind::Match(_) => Err(ConstantEvaluationError::new(
                expression.span,
                "this match expression is not a supported compile-time annotation constant",
            )),
            ExpressionKind::Quote(_) => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot contain quote expressions",
            )),
            ExpressionKind::This | ExpressionKind::Super => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot use `this` or `super`",
            )),
        }
    }

    fn evaluate_unary(
        &self,
        operator: UnaryOperator,
        value: ConstantValue,
        span: Span,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        apply_constant_unary(operator, value, span)
    }

    fn evaluate_binary(
        &self,
        operator: BinaryOperator,
        left: &Expression,
        right: &Expression,
        span: Span,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        if matches!(
            operator,
            BinaryOperator::LogicalAnd
                | BinaryOperator::LogicalOr
                | BinaryOperator::NullishCoalescing
        ) {
            let left = self.evaluate_constant(left)?;
            let left_truthy = constant_is_truthy(&left);
            return match operator {
                BinaryOperator::LogicalAnd if !left_truthy => Ok(left),
                BinaryOperator::LogicalOr if left_truthy => Ok(left),
                BinaryOperator::NullishCoalescing
                    if !matches!(left, ConstantValue::Null | ConstantValue::Undefined) =>
                {
                    Ok(left)
                }
                _ => self.evaluate_constant(right),
            };
        }

        let left = self.evaluate_constant(left)?;
        let right = self.evaluate_constant(right)?;
        apply_constant_binary(operator, left, right, span)
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate_conversion_call(
        &self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        optional: bool,
        span: Span,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        let ExpressionKind::Identifier(identifier) = &callee.kind else {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation values cannot contain ordinary function calls or Promise values",
            ));
        };
        if identifier.name == "Promise" {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation values cannot contain Promise values",
            ));
        }
        if identifier.name == "Symbol" {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation values cannot contain Symbol values",
            ));
        }
        if !matches!(
            identifier.name.as_str(),
            "Number" | "String" | "Boolean" | "BigInt"
        ) || self.environment.runtime_values.contains(&identifier.name)
            || self.environment.classes.contains(&identifier.name)
        {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation values may only call the deterministic Number, String, Boolean, or BigInt conversions",
            ));
        }
        if optional
            || trailing_closure.is_some()
            || !type_arguments.is_empty()
            || arguments.len() != 1
        {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation conversion expressions require exactly one non-spread argument without generics, optional chaining, or closures",
            ));
        }
        let CallArgument::Expression(argument) = &arguments[0] else {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation conversion expressions require a non-spread argument",
            ));
        };
        let value = self.evaluate_constant(argument)?;
        apply_constant_conversion(&identifier.name, value, span)
    }

    fn evaluate_constant_member(
        &self,
        object: &Expression,
        property: &Identifier,
        span: Span,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        let Some(identifier) = (match &object.kind {
            ExpressionKind::Identifier(identifier) => Some(identifier),
            _ => None,
        }) else {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation values must be compile-time constants; only constant enum member access is supported",
            ));
        };
        if identifier.name == "Promise" {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation values cannot contain Promise values",
            ));
        }
        if identifier.name == "Symbol" {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation values cannot contain Symbol values",
            ));
        }
        if let Some(enum_info) = self.environment.enums.get(&identifier.name) {
            if !enum_info.constant {
                return Err(ConstantEvaluationError::new(
                    span,
                    "annotation values cannot reference data-carrying enum variants",
                ));
            }
            if !enum_info.members.contains(&property.name) {
                return Err(ConstantEvaluationError::new(
                    span,
                    format!(
                        "unknown enum member `{}.{}`",
                        identifier.name, property.name
                    ),
                ));
            }
            return Ok(ConstantValue::Enum {
                name: identifier.name.clone(),
                member: property.name.clone(),
            });
        }

        let imported = self.environment.imports.get(&identifier.name);
        let canonical = imported.map_or(identifier.name.as_str(), |imported| {
            imported.canonical.as_str()
        });
        if imported.is_some_and(|imported| imported.module == "std")
            && stdlib::has_enum_member("std", canonical, &property.name)
        {
            return Ok(ConstantValue::Enum {
                name: canonical.to_owned(),
                member: property.name.clone(),
            });
        }
        if is_builtin_constant_enum(canonical) {
            return Err(ConstantEvaluationError::new(
                span,
                format!("unknown enum member `{}.{}`", canonical, property.name),
            ));
        }
        Err(ConstantEvaluationError::new(
            span,
            "annotation values must be compile-time constants; runtime member access is not allowed",
        ))
    }

    fn evaluate_template(
        &self,
        template: &TemplateLiteral,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        if template.quasis.len() != template.expressions.len() + 1 {
            return Err(ConstantEvaluationError::new(
                template.span,
                "malformed template literal in annotation constant expression",
            ));
        }
        let mut value = String::new();
        for (index, quasi) in template.quasis.iter().enumerate() {
            value.push_str(&cook_template_quasi(&quasi.raw));
            if let Some(expression) = template.expressions.get(index) {
                let expression_value = self.evaluate_constant(expression)?;
                let Some(expression_string) = constant_to_string(&expression_value) else {
                    return Err(ConstantEvaluationError::new(
                        expression.span,
                        format!(
                            "annotation template interpolation cannot convert `{}` to String",
                            expression_value.category()
                        ),
                    ));
                };
                value.push_str(&expression_string);
            }
        }
        Ok(ConstantValue::String(value))
    }

    fn constant_matches_type(
        &self,
        value: &ConstantValue,
        type_node: &TypeNode,
        substitutions: &HashMap<String, TypeNode>,
        seen: &mut HashSet<String>,
    ) -> bool {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                if let Some(substituted) = substitutions.get(&name.name) {
                    let key = format!("annotation-value-substitution:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let matches =
                        self.constant_matches_type(value, substituted, substitutions, seen);
                    seen.remove(&key);
                    return matches;
                }
                if self.environment.annotations.contains(&name.name) {
                    return matches!(
                        value,
                        ConstantValue::Annotation {
                            name: value_name,
                            ..
                        } if value_name == &name.name
                    );
                }
                if let Some(enum_info) = self.environment.enums.get(&name.name) {
                    return enum_info.constant
                        && matches!(
                            value,
                            ConstantValue::Enum {
                                name: value_name,
                                ..
                            } if value_name == &name.name
                        );
                }
                if let Some(alias) = self.environment.aliases.get(&name.name) {
                    let key = format!("annotation-value-alias:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let merged = self.merge_type_parameter_substitutions(
                        &alias.type_parameters,
                        arguments,
                        substitutions,
                    );
                    let matches = self.constant_matches_type(value, &alias.target, &merged, seen);
                    seen.remove(&key);
                    return matches;
                }
                if self.environment.classes.contains(&name.name) {
                    return false;
                }
                if let Some(interface) = self.environment.interfaces.get(&name.name) {
                    if !interface.transparent {
                        return false;
                    }
                    if interface.extends.is_empty() {
                        return true;
                    }
                    let merged = self.merge_type_parameter_substitutions(
                        &interface.type_parameters,
                        arguments,
                        substitutions,
                    );
                    return interface.extends.iter().any(|extended| {
                        self.constant_matches_type(value, extended, &merged, seen)
                    });
                }

                let imported = self.environment.imports.get(&name.name);
                let canonical =
                    imported.map_or(name.name.as_str(), |imported| imported.canonical.as_str());
                match canonical {
                    "Number" => matches!(value, ConstantValue::Number(_)),
                    "String" => matches!(value, ConstantValue::String(_)),
                    "Boolean" => matches!(value, ConstantValue::Boolean(_)),
                    "BigInt" => matches!(value, ConstantValue::BigInt(_)),
                    "null" => matches!(value, ConstantValue::Null),
                    "undefined" => matches!(value, ConstantValue::Undefined),
                    "Array" | "ReadonlyArray" if arguments.len() == 1 => {
                        matches!(
                            value,
                            ConstantValue::Array(elements)
                                if elements.iter().all(|element| {
                                    self.constant_matches_type(
                                        element,
                                        &arguments[0],
                                        substitutions,
                                        seen,
                                    )
                                })
                        )
                    }
                    canonical if is_builtin_constant_enum(canonical) => matches!(
                        value,
                        ConstantValue::Enum {
                            name: value_name,
                            ..
                        } if value_name == canonical
                    ),
                    _ if imported.is_some_and(|imported| imported.module.starts_with("std")) => {
                        false
                    }
                    _ => true,
                }
            }
            TypeNodeKind::Qualified { name, arguments } => {
                let Some(last) = name.segments.last() else {
                    return false;
                };
                if name
                    .segments
                    .first()
                    .is_some_and(|first| self.environment.ast_namespaces.contains(&first.name))
                {
                    return false;
                }
                match last.name.as_str() {
                    "Number" => matches!(value, ConstantValue::Number(_)),
                    "String" => matches!(value, ConstantValue::String(_)),
                    "Boolean" => matches!(value, ConstantValue::Boolean(_)),
                    "BigInt" => matches!(value, ConstantValue::BigInt(_)),
                    "null" => matches!(value, ConstantValue::Null),
                    "undefined" => matches!(value, ConstantValue::Undefined),
                    "Array" | "ReadonlyArray" if arguments.len() == 1 => {
                        matches!(
                            value,
                            ConstantValue::Array(elements)
                                if elements.iter().all(|element| {
                                    self.constant_matches_type(
                                        element,
                                        &arguments[0],
                                        substitutions,
                                        seen,
                                    )
                                })
                        )
                    }
                    canonical if is_builtin_constant_enum(canonical) => matches!(
                        value,
                        ConstantValue::Enum {
                            name: value_name,
                            ..
                        } if value_name == canonical
                    ),
                    _ => true,
                }
            }
            TypeNodeKind::Array(inner) => match value {
                ConstantValue::Array(elements) => elements
                    .iter()
                    .all(|element| self.constant_matches_type(element, inner, substitutions, seen)),
                _ => false,
            },
            TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => {
                self.constant_matches_type(value, inner, substitutions, seen)
            }
            TypeNodeKind::Tuple(elements) => match value {
                ConstantValue::Array(values) => {
                    values.len() == elements.len()
                        && values.iter().zip(elements).all(|(value, element)| {
                            self.constant_matches_type(value, element, substitutions, seen)
                        })
                }
                _ => false,
            },
            TypeNodeKind::NamedTupleElement {
                type_node: inner, ..
            } => self.constant_matches_type(value, inner, substitutions, seen),
            TypeNodeKind::Literal(literal) => constant_matches_literal(value, literal),
            _ => false,
        }
    }
}

fn parse_number_literal(text: &str) -> Option<f64> {
    parse_numeric_text(text, true)
}

fn parse_bigint_literal(text: &str) -> Option<i128> {
    parse_bigint_text(text.strip_suffix('n').unwrap_or(text), true)
}

fn parse_numeric_text(text: &str, allow_separators: bool) -> Option<f64> {
    let normalized = if allow_separators {
        text.replace('_', "")
    } else {
        text.to_owned()
    };
    let Some(prefix) = normalized.get(..2) else {
        return normalized.parse::<f64>().ok();
    };
    let radix = match prefix {
        "0x" | "0X" => 16,
        "0o" | "0O" => 8,
        "0b" | "0B" => 2,
        _ => return normalized.parse::<f64>().ok(),
    };
    u128::from_str_radix(&normalized[2..], radix)
        .ok()
        .map(|value| value as f64)
}

fn parse_bigint_text(text: &str, allow_separators: bool) -> Option<i128> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if allow_separators {
        trimmed.replace('_', "")
    } else {
        trimmed.to_owned()
    };
    let (negative, unsigned) = match normalized.as_bytes().first() {
        Some(b'-') => (true, &normalized[1..]),
        Some(b'+') => (false, &normalized[1..]),
        _ => (false, normalized.as_str()),
    };
    let (radix, digits) = if let Some(digits) = unsigned
        .strip_prefix("0x")
        .or_else(|| unsigned.strip_prefix("0X"))
    {
        (16, digits)
    } else if let Some(digits) = unsigned
        .strip_prefix("0o")
        .or_else(|| unsigned.strip_prefix("0O"))
    {
        (8, digits)
    } else if let Some(digits) = unsigned
        .strip_prefix("0b")
        .or_else(|| unsigned.strip_prefix("0B"))
    {
        (2, digits)
    } else {
        (10, unsigned)
    };
    let magnitude = u128::from_str_radix(digits, radix).ok()?;
    if negative {
        if magnitude == i128::MAX as u128 + 1 {
            Some(i128::MIN)
        } else {
            i128::try_from(magnitude).ok()?.checked_neg()
        }
    } else {
        i128::try_from(magnitude).ok()
    }
}

fn finite_number(value: f64, span: Span) -> Result<ConstantValue, ConstantEvaluationError> {
    if value.is_finite() {
        Ok(ConstantValue::Number(value))
    } else {
        Err(ConstantEvaluationError::new(
            span,
            "annotation constant expression produced a non-finite Number",
        ))
    }
}

fn constant_is_truthy(value: &ConstantValue) -> bool {
    match value {
        ConstantValue::Number(value) => *value != 0.0 && !value.is_nan(),
        ConstantValue::BigInt(value) => *value != 0,
        ConstantValue::String(value) => !value.is_empty(),
        ConstantValue::Boolean(value) => *value,
        ConstantValue::Null | ConstantValue::Undefined => false,
        ConstantValue::Array(_) | ConstantValue::Enum { .. } | ConstantValue::Annotation { .. } => {
            true
        }
    }
}

fn constant_to_string(value: &ConstantValue) -> Option<String> {
    match value {
        ConstantValue::Number(value) => Some(number_to_string(*value)),
        ConstantValue::BigInt(value) => Some(value.to_string()),
        ConstantValue::String(value) => Some(value.clone()),
        ConstantValue::Boolean(value) => Some(value.to_string()),
        ConstantValue::Null => Some("null".to_owned()),
        ConstantValue::Undefined => Some("undefined".to_owned()),
        ConstantValue::Array(elements) => {
            let mut values = Vec::with_capacity(elements.len());
            for element in elements {
                if !matches!(element, ConstantValue::Null | ConstantValue::Undefined) {
                    values.push(constant_to_string(element)?);
                } else {
                    values.push(String::new());
                }
            }
            Some(values.join(","))
        }
        ConstantValue::Enum { .. } | ConstantValue::Annotation { .. } => None,
    }
}

fn number_to_string(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value == f64::INFINITY {
        return "Infinity".to_owned();
    }
    if value == f64::NEG_INFINITY {
        return "-Infinity".to_owned();
    }
    if value.fract() == 0.0 && value.abs() < 1e21 {
        format!("{value:.0}")
    } else {
        value.to_string()
    }
}

fn number_to_uint32(value: f64) -> u32 {
    if !value.is_finite() || value == 0.0 {
        return 0;
    }
    value.trunc().rem_euclid(4_294_967_296.0) as u32
}

fn number_to_int32(value: f64) -> i32 {
    number_to_uint32(value) as i32
}

fn apply_constant_unary(
    operator: UnaryOperator,
    value: ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    match operator {
        UnaryOperator::Not => Ok(ConstantValue::Boolean(!constant_is_truthy(&value))),
        UnaryOperator::Negate => match value {
            ConstantValue::Number(value) => {
                let value = -value;
                if value.is_finite() {
                    Ok(ConstantValue::Number(value))
                } else {
                    Err(ConstantEvaluationError::new(
                        span,
                        "annotation constant expression produced a non-finite Number",
                    ))
                }
            }
            ConstantValue::BigInt(value) => value
                .checked_neg()
                .map(ConstantValue::BigInt)
                .ok_or_else(|| {
                    ConstantEvaluationError::new(
                        span,
                        "annotation BigInt negation is outside the supported constant range",
                    )
                }),
            value => Err(ConstantEvaluationError::new(
                span,
                format!(
                    "annotation unary negation requires a Number or BigInt, found `{}`",
                    value.category()
                ),
            )),
        },
        UnaryOperator::Positive => match value {
            ConstantValue::Number(value) => {
                if value.is_finite() {
                    Ok(ConstantValue::Number(value))
                } else {
                    Err(ConstantEvaluationError::new(
                        span,
                        "annotation constant expression produced a non-finite Number",
                    ))
                }
            }
            value => Err(ConstantEvaluationError::new(
                span,
                format!(
                    "annotation unary plus requires a Number, found `{}`",
                    value.category()
                ),
            )),
        },
        UnaryOperator::BitwiseNot => match value {
            ConstantValue::Number(value) => {
                Ok(ConstantValue::Number(f64::from(!number_to_int32(value))))
            }
            ConstantValue::BigInt(value) => Ok(ConstantValue::BigInt(!value)),
            value => Err(ConstantEvaluationError::new(
                span,
                format!(
                    "annotation bitwise negation requires a Number or BigInt, found `{}`",
                    value.category()
                ),
            )),
        },
    }
}

fn apply_constant_binary(
    operator: BinaryOperator,
    left: ConstantValue,
    right: ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    match operator {
        BinaryOperator::Add => match (left, right) {
            (left, right)
                if matches!(&left, ConstantValue::String(_))
                    || matches!(&right, ConstantValue::String(_)) =>
            {
                let Some(left) = constant_to_string(&left) else {
                    return Err(ConstantEvaluationError::new(
                        span,
                        "annotation string concatenation requires convertable constant operands",
                    ));
                };
                let Some(right) = constant_to_string(&right) else {
                    return Err(ConstantEvaluationError::new(
                        span,
                        "annotation string concatenation requires convertable constant operands",
                    ));
                };
                Ok(ConstantValue::String(left + &right))
            }
            (ConstantValue::Number(left), ConstantValue::Number(right)) => {
                finite_number(left + right, span)
            }
            (ConstantValue::BigInt(left), ConstantValue::BigInt(right)) => left
                .checked_add(right)
                .map(ConstantValue::BigInt)
                .ok_or_else(|| {
                    ConstantEvaluationError::new(
                        span,
                        "annotation BigInt addition is outside the supported constant range",
                    )
                }),
            (left, right) => numeric_operand_mismatch("addition", &left, &right, span),
        },
        BinaryOperator::Subtract => match (left, right) {
            (ConstantValue::Number(left), ConstantValue::Number(right)) => {
                finite_number(left - right, span)
            }
            (ConstantValue::BigInt(left), ConstantValue::BigInt(right)) => left
                .checked_sub(right)
                .map(ConstantValue::BigInt)
                .ok_or_else(|| {
                    ConstantEvaluationError::new(
                        span,
                        "annotation BigInt subtraction is outside the supported constant range",
                    )
                }),
            (left, right) => numeric_operand_mismatch("subtraction", &left, &right, span),
        },
        BinaryOperator::Multiply => match (left, right) {
            (ConstantValue::Number(left), ConstantValue::Number(right)) => {
                finite_number(left * right, span)
            }
            (ConstantValue::BigInt(left), ConstantValue::BigInt(right)) => left
                .checked_mul(right)
                .map(ConstantValue::BigInt)
                .ok_or_else(|| {
                    ConstantEvaluationError::new(
                        span,
                        "annotation BigInt multiplication is outside the supported constant range",
                    )
                }),
            (left, right) => numeric_operand_mismatch("multiplication", &left, &right, span),
        },
        BinaryOperator::Divide => match (left, right) {
            (ConstantValue::Number(left), ConstantValue::Number(right)) => {
                if right == 0.0 {
                    Err(ConstantEvaluationError::new(
                        span,
                        "annotation constant expression cannot divide by zero",
                    ))
                } else {
                    finite_number(left / right, span)
                }
            }
            (ConstantValue::BigInt(left), ConstantValue::BigInt(right)) => {
                if right == 0 {
                    Err(ConstantEvaluationError::new(
                        span,
                        "annotation constant expression cannot divide by zero",
                    ))
                } else {
                    left.checked_div(right)
                        .map(ConstantValue::BigInt)
                        .ok_or_else(|| {
                            ConstantEvaluationError::new(
                                span,
                                "annotation BigInt division is outside the supported constant range",
                            )
                        })
                }
            }
            (left, right) => numeric_operand_mismatch("division", &left, &right, span),
        },
        BinaryOperator::Remainder => match (left, right) {
            (ConstantValue::Number(left), ConstantValue::Number(right)) => {
                if right == 0.0 {
                    Err(ConstantEvaluationError::new(
                        span,
                        "annotation constant expression cannot divide by zero",
                    ))
                } else {
                    finite_number(left % right, span)
                }
            }
            (ConstantValue::BigInt(left), ConstantValue::BigInt(right)) => {
                if right == 0 {
                    Err(ConstantEvaluationError::new(
                        span,
                        "annotation constant expression cannot divide by zero",
                    ))
                } else {
                    left.checked_rem(right)
                        .map(ConstantValue::BigInt)
                        .ok_or_else(|| {
                            ConstantEvaluationError::new(
                                span,
                                "annotation BigInt remainder is outside the supported constant range",
                            )
                        })
                }
            }
            (left, right) => numeric_operand_mismatch("remainder", &left, &right, span),
        },
        BinaryOperator::Exponent => match (left, right) {
            (ConstantValue::Number(left), ConstantValue::Number(right)) => {
                finite_number(left.powf(right), span)
            }
            (ConstantValue::BigInt(left), ConstantValue::BigInt(right)) => {
                let Ok(exponent) = u32::try_from(right) else {
                    return Err(ConstantEvaluationError::new(
                        span,
                        "annotation BigInt exponent must be a non-negative 32-bit integer",
                    ));
                };
                left.checked_pow(exponent)
                    .map(ConstantValue::BigInt)
                    .ok_or_else(|| {
                        ConstantEvaluationError::new(
                            span,
                            "annotation BigInt exponentiation is outside the supported constant range",
                        )
                    })
            }
            (left, right) => numeric_operand_mismatch("exponentiation", &left, &right, span),
        },
        BinaryOperator::Equal | BinaryOperator::NotEqual => {
            let equal = constant_loose_equal(&left, &right);
            Ok(ConstantValue::Boolean(
                if operator == BinaryOperator::Equal {
                    equal
                } else {
                    !equal
                },
            ))
        }
        BinaryOperator::StrictEqual | BinaryOperator::StrictNotEqual => {
            let equal = constant_strict_equal(&left, &right);
            Ok(ConstantValue::Boolean(
                if operator == BinaryOperator::StrictEqual {
                    equal
                } else {
                    !equal
                },
            ))
        }
        BinaryOperator::Less
        | BinaryOperator::LessEqual
        | BinaryOperator::Greater
        | BinaryOperator::GreaterEqual => {
            let ordering = constant_ordering(&left, &right, span)?;
            let value = match operator {
                BinaryOperator::Less => ordering == std::cmp::Ordering::Less,
                BinaryOperator::LessEqual => ordering != std::cmp::Ordering::Greater,
                BinaryOperator::Greater => ordering == std::cmp::Ordering::Greater,
                BinaryOperator::GreaterEqual => ordering != std::cmp::Ordering::Less,
                _ => false,
            };
            Ok(ConstantValue::Boolean(value))
        }
        BinaryOperator::ShiftLeft
        | BinaryOperator::ShiftRight
        | BinaryOperator::UnsignedShiftRight
        | BinaryOperator::BitwiseAnd
        | BinaryOperator::BitwiseOr
        | BinaryOperator::BitwiseXor => apply_bitwise_binary(operator, left, right, span),
        BinaryOperator::LogicalAnd
        | BinaryOperator::LogicalOr
        | BinaryOperator::NullishCoalescing => Err(ConstantEvaluationError::new(
            span,
            "annotation logical operators require compile-time evaluable branches",
        )),
    }
}

fn numeric_operand_mismatch(
    operation: &str,
    left: &ConstantValue,
    right: &ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    Err(ConstantEvaluationError::new(
        span,
        format!(
            "annotation {operation} requires matching Number or BigInt operands, found `{}` and `{}`",
            left.category(),
            right.category()
        ),
    ))
}

fn constant_strict_equal(left: &ConstantValue, right: &ConstantValue) -> bool {
    left == right
}

fn constant_loose_equal(left: &ConstantValue, right: &ConstantValue) -> bool {
    if constant_strict_equal(left, right) {
        return true;
    }
    match (left, right) {
        (ConstantValue::Null, ConstantValue::Undefined)
        | (ConstantValue::Undefined, ConstantValue::Null) => true,
        (ConstantValue::Number(left), ConstantValue::String(right))
        | (ConstantValue::String(right), ConstantValue::Number(left)) => {
            parse_numeric_text(right.trim(), false).is_some_and(|right| *left == right)
        }
        (ConstantValue::Boolean(left), ConstantValue::Number(right))
        | (ConstantValue::Number(right), ConstantValue::Boolean(left)) => {
            f64::from(u8::from(*left)) == *right
        }
        (ConstantValue::Boolean(left), ConstantValue::String(right))
        | (ConstantValue::String(right), ConstantValue::Boolean(left)) => {
            parse_numeric_text(right.trim(), false)
                .is_some_and(|right| f64::from(u8::from(*left)) == right)
        }
        (ConstantValue::BigInt(left), ConstantValue::Number(right))
        | (ConstantValue::Number(right), ConstantValue::BigInt(left)) => {
            right.is_finite() && right.fract() == 0.0 && *left as f64 == *right
        }
        _ => false,
    }
}

fn constant_ordering(
    left: &ConstantValue,
    right: &ConstantValue,
    span: Span,
) -> Result<std::cmp::Ordering, ConstantEvaluationError> {
    match (left, right) {
        (ConstantValue::Number(left), ConstantValue::Number(right)) => {
            left.partial_cmp(right).ok_or_else(|| {
                ConstantEvaluationError::new(
                    span,
                    "annotation comparison is not deterministic for NaN",
                )
            })
        }
        (ConstantValue::String(left), ConstantValue::String(right)) => Ok(left.cmp(right)),
        (ConstantValue::BigInt(left), ConstantValue::BigInt(right)) => Ok(left.cmp(right)),
        (ConstantValue::Boolean(left), ConstantValue::Boolean(right)) => Ok(left.cmp(right)),
        _ => Err(ConstantEvaluationError::new(
            span,
            "annotation comparison requires two compatible primitive constants",
        )),
    }
}

fn apply_bitwise_binary(
    operator: BinaryOperator,
    left: ConstantValue,
    right: ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    match (left, right) {
        (ConstantValue::Number(left), ConstantValue::Number(right)) => {
            let left = number_to_int32(left);
            let right = number_to_int32(right);
            let value = match operator {
                BinaryOperator::ShiftLeft => left.wrapping_shl(number_to_uint32(right as f64) & 31),
                BinaryOperator::ShiftRight => {
                    left.wrapping_shr(number_to_uint32(right as f64) & 31)
                }
                BinaryOperator::UnsignedShiftRight => {
                    let value = (left as u32).wrapping_shr(number_to_uint32(right as f64) & 31);
                    return Ok(ConstantValue::Number(f64::from(value)));
                }
                BinaryOperator::BitwiseAnd => left & right,
                BinaryOperator::BitwiseOr => left | right,
                BinaryOperator::BitwiseXor => left ^ right,
                _ => {
                    return Err(ConstantEvaluationError::new(
                        span,
                        "unsupported annotation bitwise operator",
                    ));
                }
            };
            Ok(ConstantValue::Number(f64::from(value)))
        }
        (ConstantValue::BigInt(left), ConstantValue::BigInt(right)) => {
            let value = match operator {
                BinaryOperator::ShiftLeft => {
                    let Ok(shift) = u32::try_from(right) else {
                        return Err(ConstantEvaluationError::new(
                            span,
                            "annotation BigInt shift must be a non-negative 32-bit integer",
                        ));
                    };
                    left.checked_shl(shift)
                }
                BinaryOperator::ShiftRight => {
                    let Ok(shift) = u32::try_from(right) else {
                        return Err(ConstantEvaluationError::new(
                            span,
                            "annotation BigInt shift must be a non-negative 32-bit integer",
                        ));
                    };
                    left.checked_shr(shift)
                }
                BinaryOperator::BitwiseAnd => Some(left & right),
                BinaryOperator::BitwiseOr => Some(left | right),
                BinaryOperator::BitwiseXor => Some(left ^ right),
                BinaryOperator::UnsignedShiftRight => {
                    return Err(ConstantEvaluationError::new(
                        span,
                        "annotation BigInt values do not support unsigned right shift",
                    ));
                }
                _ => None,
            };
            value.map(ConstantValue::BigInt).ok_or_else(|| {
                ConstantEvaluationError::new(
                    span,
                    "annotation BigInt bitwise expression is outside the supported constant range",
                )
            })
        }
        (left, right) => numeric_operand_mismatch("bitwise operation", &left, &right, span),
    }
}

fn apply_constant_conversion(
    name: &str,
    value: ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    match name {
        "Number" => match value {
            ConstantValue::Number(value) => {
                if value.is_finite() {
                    Ok(ConstantValue::Number(value))
                } else {
                    Err(ConstantEvaluationError::new(
                        span,
                        "annotation Number conversion produced a non-finite value",
                    ))
                }
            }
            ConstantValue::BigInt(value) => finite_number(value as f64, span),
            ConstantValue::String(value) => {
                let text = value.trim();
                let value = if text.is_empty() {
                    0.0
                } else {
                    parse_numeric_text(text, false).ok_or_else(|| {
                        ConstantEvaluationError::new(
                            span,
                            "annotation Number conversion requires a valid numeric String",
                        )
                    })?
                };
                finite_number(value, span)
            }
            ConstantValue::Boolean(value) => Ok(ConstantValue::Number(f64::from(u8::from(value)))),
            ConstantValue::Null => Ok(ConstantValue::Number(0.0)),
            ConstantValue::Undefined => Err(ConstantEvaluationError::new(
                span,
                "annotation Number conversion of undefined is not a finite Number",
            )),
            value => Err(ConstantEvaluationError::new(
                span,
                format!(
                    "annotation Number conversion does not accept `{}`",
                    value.category()
                ),
            )),
        },
        "String" => constant_to_string(&value)
            .map(ConstantValue::String)
            .ok_or_else(|| {
                ConstantEvaluationError::new(
                    span,
                    format!(
                        "annotation String conversion does not accept `{}`",
                        value.category()
                    ),
                )
            }),
        "Boolean" => Ok(ConstantValue::Boolean(constant_is_truthy(&value))),
        "BigInt" => match value {
            ConstantValue::BigInt(value) => Ok(ConstantValue::BigInt(value)),
            ConstantValue::Boolean(value) => {
                Ok(ConstantValue::BigInt(i128::from(u8::from(value))))
            }
            ConstantValue::String(value) if value.trim().is_empty() => {
                Ok(ConstantValue::BigInt(0))
            }
            ConstantValue::String(value) => parse_bigint_text(&value, false)
                .map(ConstantValue::BigInt)
                .ok_or_else(|| {
                    ConstantEvaluationError::new(
                        span,
                        "annotation BigInt conversion requires an integer String within the supported constant range",
                    )
                }),
            ConstantValue::Number(value)
                if value.is_finite()
                    && value.fract() == 0.0
                    && value >= i128::MIN as f64
                    && value <= i128::MAX as f64 =>
            {
                Ok(ConstantValue::BigInt(value as i128))
            }
            ConstantValue::Number(_) => Err(ConstantEvaluationError::new(
                span,
                "annotation BigInt conversion requires a finite integral Number",
            )),
            value => Err(ConstantEvaluationError::new(
                span,
                format!(
                    "annotation BigInt conversion does not accept `{}`",
                    value.category()
                ),
            )),
        },
        _ => Err(ConstantEvaluationError::new(
            span,
            "unsupported annotation constant conversion",
        )),
    }
}

fn evaluate_constant_index(
    object: &ConstantValue,
    index: &ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    let index = constant_index_value(index, span)?;
    match object {
        ConstantValue::Array(elements) => elements.get(index).cloned().ok_or_else(|| {
            ConstantEvaluationError::new(span, "annotation constant array index is out of bounds")
        }),
        ConstantValue::String(value) => value
            .chars()
            .nth(index)
            .map(|character| ConstantValue::String(character.to_string()))
            .ok_or_else(|| {
                ConstantEvaluationError::new(
                    span,
                    "annotation constant string index is out of bounds",
                )
            }),
        value => Err(ConstantEvaluationError::new(
            span,
            format!(
                "annotation constant indexing is not supported for `{}`",
                value.category()
            ),
        )),
    }
}

fn constant_index_value(
    index: &ConstantValue,
    span: Span,
) -> Result<usize, ConstantEvaluationError> {
    let index = match index {
        ConstantValue::Number(value)
            if value.is_finite() && *value >= 0.0 && value.fract() == 0.0 =>
        {
            usize::try_from(*value as u128).ok()
        }
        ConstantValue::BigInt(value) if *value >= 0 => usize::try_from(*value).ok(),
        ConstantValue::String(value) => value.parse::<usize>().ok(),
        _ => None,
    };
    index.ok_or_else(|| {
        ConstantEvaluationError::new(
            span,
            "annotation constant index must be a non-negative integer",
        )
    })
}

fn constant_matches_literal(value: &ConstantValue, literal: &TypeLiteral) -> bool {
    match (value, literal) {
        (ConstantValue::Number(value), TypeLiteral::Number(text)) => {
            parse_number_literal(text).is_some_and(|literal| *value == literal)
        }
        (ConstantValue::BigInt(value), TypeLiteral::BigInt(text)) => {
            parse_bigint_literal(text).is_some_and(|literal| *value == literal)
        }
        (ConstantValue::String(value), TypeLiteral::String(literal)) => value == &literal.value,
        (ConstantValue::Boolean(value), TypeLiteral::Boolean(literal)) => value == literal,
        (ConstantValue::Null, TypeLiteral::Null) => true,
        (ConstantValue::Undefined, TypeLiteral::Undefined) => true,
        _ => false,
    }
}

fn cook_template_quasi(raw: &str) -> String {
    let mut result = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(character) = chars.next() {
        if character != '\\' {
            result.push(character);
            continue;
        }
        let Some(escaped) = chars.next() else {
            break;
        };
        match escaped {
            'b' => result.push('\u{0008}'),
            'f' => result.push('\u{000C}'),
            'n' => result.push('\n'),
            'r' => result.push('\r'),
            't' => result.push('\t'),
            'v' => result.push('\u{000B}'),
            '0' => result.push('\0'),
            '\\' => result.push('\\'),
            '`' => result.push('`'),
            '$' => result.push('$'),
            '\'' => result.push('\''),
            '"' => result.push('"'),
            '\n' | '\u{2028}' | '\u{2029}' => {}
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
            }
            'x' => {
                let mut digits = String::new();
                for _ in 0..2 {
                    if let Some(digit) = chars.next() {
                        digits.push(digit);
                    }
                }
                if let Ok(value) = u32::from_str_radix(&digits, 16) {
                    if let Some(character) = char::from_u32(value) {
                        result.push(character);
                    }
                }
            }
            'u' => {
                let digits = if chars.peek() == Some(&'{') {
                    chars.next();
                    let mut digits = String::new();
                    for digit in chars.by_ref() {
                        if digit == '}' {
                            break;
                        }
                        digits.push(digit);
                    }
                    Some(digits)
                } else {
                    let mut digits = String::new();
                    for _ in 0..4 {
                        if let Some(digit) = chars.next() {
                            digits.push(digit);
                        }
                    }
                    Some(digits)
                };
                if let Some(digits) = digits {
                    if let Ok(value) = u32::from_str_radix(&digits, 16) {
                        if let Some(character) = char::from_u32(value) {
                            result.push(character);
                        }
                    }
                }
            }
            other => result.push(other),
        }
    }
    result
}

fn annotation_type_display(type_node: &TypeNode) -> String {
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
                        .map(annotation_type_display)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeNodeKind::Qualified { name, arguments } => {
            let name = name
                .segments
                .iter()
                .map(|segment| segment.name.as_str())
                .collect::<Vec<_>>()
                .join(".");
            if arguments.is_empty() {
                name
            } else {
                format!(
                    "{name}<{}>",
                    arguments
                        .iter()
                        .map(annotation_type_display)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeNodeKind::Literal(literal) => match literal {
            TypeLiteral::String(value) => format!("{:?}", value.value),
            TypeLiteral::Number(value) | TypeLiteral::BigInt(value) => value.clone(),
            TypeLiteral::Boolean(value) => value.to_string(),
            TypeLiteral::Null => "null".to_owned(),
            TypeLiteral::Undefined => "undefined".to_owned(),
        },
        TypeNodeKind::Array(inner) => format!("{}[]", annotation_type_display(inner)),
        TypeNodeKind::Readonly(inner) => {
            format!("readonly {}", annotation_type_display(inner))
        }
        TypeNodeKind::Tuple(elements) => format!(
            "[{}]",
            elements
                .iter()
                .map(annotation_type_display)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        TypeNodeKind::Optional(inner) => format!("{}?", annotation_type_display(inner)),
        TypeNodeKind::Rest(inner) => format!("...{}", annotation_type_display(inner)),
        TypeNodeKind::NamedTupleElement {
            name,
            optional,
            type_node,
        } => format!(
            "{}{}: {}",
            name.name,
            if *optional { "?" } else { "" },
            annotation_type_display(type_node)
        ),
        TypeNodeKind::Parenthesized(inner) => {
            format!("({})", annotation_type_display(inner))
        }
        _ => "compile-time constant type".to_owned(),
    }
}

fn annotation_parameter_modifier_is_allowed(modifier: ParameterModifier) -> bool {
    matches!(
        modifier,
        ParameterModifier::Public
            | ParameterModifier::Private
            | ParameterModifier::Protected
            | ParameterModifier::Readonly
    )
}

fn is_allowed_annotation_primitive(name: &str) -> bool {
    matches!(
        name,
        "Number" | "String" | "Boolean" | "BigInt" | "null" | "undefined"
    )
}

fn is_array_type_name(name: &str) -> bool {
    matches!(name, "Array" | "ReadonlyArray")
}

fn is_builtin_constant_enum(name: &str) -> bool {
    matches!(
        name,
        "AnnotationTarget"
            | "EvaluationTarget"
            | "PlatformTarget"
            | "ArchitectureTarget"
            | "Ordering"
    )
}

fn is_ast_node_name(name: &str) -> bool {
    stdlib::is_ast_node_type_name(name)
}

fn is_known_std_non_ast_type(name: &str) -> bool {
    matches!(
        name,
        "Union"
            | "Intersection"
            | "Optional"
            | "Nullable"
            | "Nullish"
            | "Constructor"
            | "InstanceType"
            | "ConstructorParameters"
            | "Awaited"
            | "AwaitedError"
            | "Awaitable"
            | "Iterator"
            | "Iterable"
            | "Generator"
            | "IteratorResult"
            | "ReadonlyArray"
            | "ReadonlyMap"
            | "ReadonlySet"
            | "Disposable"
            | "Cloneable"
            | "Hashable"
            | "TypeChecker"
            | "MacroContext"
    )
}

fn simple_annotation_name(annotation: &Annotation) -> Option<&str> {
    if annotation.name.segments.len() == 1 {
        Some(&annotation.name.segments[0].name)
    } else {
        None
    }
}

fn statement_child_statements(statement: &Statement) -> Vec<&Statement> {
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
        | StatementKind::Annotation(_)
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

fn annotation_target_value(expression: &Expression) -> Option<&str> {
    match &expression.kind {
        ExpressionKind::Member {
            object, property, ..
        } if matches!(
            &object.kind,
            ExpressionKind::Identifier(identifier) if identifier.name == "AnnotationTarget"
        ) =>
        {
            Some(&property.name)
        }
        ExpressionKind::Parenthesized(inner) => annotation_target_value(inner),
        _ => None,
    }
}

fn is_builtin_annotation(name: &str) -> bool {
    BUILTIN_ANNOTATIONS.contains(&name) || BUILTIN_CONDITIONAL_ANNOTATIONS.contains(&name)
}

fn is_removed_builtin_annotation(name: &str) -> bool {
    matches!(
        name,
        "Throws"
            | "MacroPhase"
            | "Fixity"
            | "Operator"
            | "OperatorPosition"
            | "OperatorFixity"
            | "OperatorReceiver"
            | "OperatorEvaluation"
    )
}

pub(crate) fn checks_builtin(name: &str, shadowed: &HashSet<String>) -> bool {
    is_builtin_annotation(name) && !shadowed.contains(name)
}
